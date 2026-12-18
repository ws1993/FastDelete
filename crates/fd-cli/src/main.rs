//! fd-cli —— 命令行入口
//!
//! 用法：
//! ```text
//! fd-cli plan <path>...                          只打印删除计划（JSON）
//! fd-cli delete <path>... [--permanent] [--yes] [--threads N]
//! fd-cli bench <root> [--dirs N] [--per N] [--size N] [--threads 2,4,8]
//! fd-cli register | unregister | status
//! fd-cli enqueue <path>...                       右键菜单投递（多选聚合）
//! fd-cli drain                                   取出暂存路径（调试用）
//! ```

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use fd_core::{ExecOptions, Plan};
use fd_sys as sys;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        print_help();
        return ExitCode::from(64);
    }

    match args[0].as_str() {
        "plan" => cmd_plan(&args[1..]),
        "delete" => cmd_delete(&args[1..]),
        "bench" => cmd_bench(&args[1..]),
        "scan" => cmd_scan(&args[1..]),
        "register" => cmd_register(),
        "unregister" => cmd_unregister(),
        "status" => cmd_status(),
        "enqueue" => cmd_enqueue(&args[1..]),
        "drain" => cmd_drain(),
        "-h" | "--help" | "help" => {
            print_help();
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("未知子命令：{other}");
            print_help();
            ExitCode::from(64)
        }
    }
}

fn print_help() {
    println!(
        r#"fd-cli — 快速文件删除命令行

子命令：
  plan <path>...                      只打印删除计划，不动文件
  delete <path>...                   删除（默认移入回收站）
      --permanent                    直接删除（必须同时给 --yes）
      --yes                          确认直接删除
      --threads N                    并行 worker 数（默认自动 4~8）
  bench <root>                       吞吐基准（会重建目录树）
      --dirs N  --per N  --size N  --threads 2,4,8
  register                           注册右键菜单（HKCU，免管理员）
  unregister                         注销右键菜单
  status                             查看注册状态
  enqueue <path>...                  写入暂存队列（右键菜单用）
  drain                              取出并清空暂存队列

退出码：0 成功 / 1 有失败项 / 2 目标被拦截 / 3 缺少 --yes / 64 用法错误"#
    );
}

// ─────────────────────────── plan ───────────────────────────

fn cmd_plan(args: &[String]) -> ExitCode {
    let targets = collect_paths(args);
    if targets.is_empty() {
        eprintln!("缺少目标路径");
        return ExitCode::from(64);
    }
    let plan = fd_core::plan(&targets);
    println!("{}", plan_json(&plan));
    if plan.is_blocked() {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    }
}

fn plan_json(plan: &Plan) -> String {
    let mut s = String::from("{\n");
    s.push_str(&format!("  \"files\": {},\n", plan.total_files()));
    s.push_str(&format!("  \"dirs\": {},\n", plan.total_dirs()));
    s.push_str(&format!("  \"bytes\": {},\n", plan.total_bytes()));
    s.push_str(&format!("  \"isNtfs\": {},\n", plan.is_ntfs));

    s.push_str("  \"targets\": [");
    for (i, t) in plan.targets.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            "\n    {{\"path\": \"{}\", \"kind\": \"{:?}\", \"blocked\": {}}}",
            json_escape(&t.path.to_string_lossy()),
            t.kind,
            match &t.blocked {
                Some(r) => format!("\"{}\"", json_escape(r)),
                None => "null".to_string(),
            }
        ));
    }
    s.push_str("\n  ],\n");

    s.push_str("  \"risks\": [");
    for (i, r) in plan.risk_summary().iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!("\"{}\"", json_escape(r)));
    }
    s.push_str("],\n");

    s.push_str("  \"scanErrors\": [");
    for (i, (p, code)) in plan.scan_errors.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            "{{\"path\": \"{}\", \"code\": {}}}",
            json_escape(&p.to_string_lossy()),
            code
        ));
    }
    s.push_str("]\n}");
    s
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

// ─────────────────────────── delete ───────────────────────────

fn cmd_delete(args: &[String]) -> ExitCode {
    let mut permanent = false;
    let mut yes = false;
    let mut threads: Option<usize> = None;
    let mut targets: Vec<PathBuf> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--permanent" => permanent = true,
            "--yes" => yes = true,
            "--threads" => {
                i += 1;
                threads = args.get(i).and_then(|v| v.parse().ok());
            }
            other => targets.push(PathBuf::from(other)),
        }
        i += 1;
    }

    if targets.is_empty() {
        eprintln!("缺少目标路径");
        return ExitCode::from(64);
    }

    let plan = fd_core::plan(&targets);
    if plan.is_blocked() {
        eprintln!("拒绝执行：目标命中保护规则");
        for (p, reason) in plan.blocked() {
            eprintln!("  {} → {}", sys::display_path(&p), reason);
        }
        return ExitCode::from(2);
    }

    print_plan_summary(&plan);

    if permanent && !yes {
        eprintln!();
        eprintln!("⚠ 直接删除不可恢复，请加 --yes 确认（或用默认的回收站模式）");
        return ExitCode::from(3);
    }

    if permanent {
        run_permanent(&plan, threads)
    } else {
        run_recycle(&targets)
    }
}

fn print_plan_summary(plan: &Plan) {
    eprintln!(
        "目标 {} 项：{} 个文件 / {} 个目录 / {}",
        plan.targets.len(),
        plan.total_files(),
        plan.total_dirs(),
        human_bytes(plan.total_bytes())
    );
    for r in plan.risk_summary() {
        eprintln!("  · {r}");
    }
    for (p, code) in &plan.scan_errors {
        eprintln!(
            "  ! 无法读取 {}：{}",
            sys::display_path(p),
            sys::win32_message(*code)
        );
    }
}

fn run_permanent(plan: &Plan, threads: Option<usize>) -> ExitCode {
    let opts = ExecOptions {
        threads: threads.unwrap_or_else(fd_core::default_threads),
    };
    let cancel = AtomicBool::new(false);

    let report = fd_core::execute(plan, &opts, &cancel, &|p: &fd_core::Progress| {
        eprint!(
            "\r  {:.1}%  {}/{} 文件  {}  ",
            p.percent(),
            p.files_deleted,
            p.files_total,
            human_bytes(p.bytes_deleted)
        );
    });
    eprintln!();

    println!(
        "已删除 {} 个文件 / {} 个目录，{}",
        report.files_deleted,
        report.dirs_deleted,
        human_bytes(report.bytes_deleted)
    );
    println!(
        "耗时 {:.2}s，{:.0} 文件/秒，删除路径：{}",
        report.elapsed.as_secs_f64(),
        report.throughput(),
        report.method_summary()
    );

    if !report.failures.is_empty() {
        println!("\n失败 {} 项：", report.failures.len());
        for f in report.failures.iter().take(20) {
            println!("  {} → {}", sys::display_path(&f.path), f.message);
        }
        if report.failures.len() > 20 {
            println!("  … 其余 {} 项省略", report.failures.len() - 20);
        }
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn run_recycle(targets: &[PathBuf]) -> ExitCode {
    match fd_recycle::recycle_batch(targets) {
        Ok(r) => {
            println!("已移入回收站 {} 项", r.requested);
            for (p, why) in &r.skipped {
                println!("  跳过 {}：{}", sys::display_path(p), why);
            }
            if r.aborted {
                println!("shell 报告操作被中止");
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("回收站失败：{e}");
            ExitCode::from(1)
        }
    }
}

// ─────────────────────────── bench ───────────────────────────

/// 只扫描不删除：用来量化目录遍历的并行加速比
fn cmd_scan(args: &[String]) -> ExitCode {
    let mut threads = 8usize;
    let mut targets: Vec<PathBuf> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--threads" => {
                i += 1;
                threads = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(threads);
            }
            other => targets.push(PathBuf::from(other)),
        }
        i += 1;
    }
    if targets.is_empty() {
        eprintln!("缺少目标路径");
        return ExitCode::from(64);
    }

    let started = std::time::Instant::now();
    let plan = fd_core::plan_with_progress(&targets, threads, &|_| {});
    let ms = started.elapsed().as_millis();

    println!(
        "扫描完成：{} 文件 / {} 目录 / {}，耗时 {} ms（threads={}）",
        plan.total_files(),
        plan.total_dirs(),
        human_bytes(plan.total_bytes()),
        ms,
        threads
    );
    ExitCode::SUCCESS
}

fn cmd_bench(args: &[String]) -> ExitCode {
    let mut root = PathBuf::new();
    let mut dirs = 100usize;
    let mut per = 100usize;
    let mut size = 1024usize;
    let mut thread_sets: Vec<usize> = vec![1, 2, 4, 8];

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dirs" => {
                i += 1;
                dirs = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(dirs);
            }
            "--per" => {
                i += 1;
                per = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(per);
            }
            "--size" => {
                i += 1;
                size = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(size);
            }
            "--threads" => {
                i += 1;
                if let Some(list) = args.get(i) {
                    thread_sets = list
                        .split(',')
                        .filter_map(|v| v.trim().parse().ok())
                        .collect();
                }
            }
            other => root = PathBuf::from(other),
        }
        i += 1;
    }

    if root.as_os_str().is_empty() {
        eprintln!("缺少基准目录（会被清空重建，请给空目录）");
        return ExitCode::from(64);
    }

    let total = (dirs * per) as u64;
    println!(
        "基准：{} 个 {size}B 文件（{dirs} 目录 × {per}），落在 {}",
        total,
        sys::display_path(&root)
    );

    let mut rows: Vec<(usize, f64, f64, String)> = Vec::new();

    for th in &thread_sets {
        match fd_cli::build_tree(&root, dirs, per, size) {
            Ok(()) => {}
            Err(e) => {
                eprintln!("建树失败：{e}");
                return ExitCode::from(1);
            }
        }

        let plan = fd_core::plan(&[root.clone()]);
        let cancel = AtomicBool::new(false);
        let report = fd_core::execute(
            &plan,
            &ExecOptions { threads: *th },
            &cancel,
            &|_: &fd_core::Progress| {},
        );

        let secs = report.elapsed.as_secs_f64();
        println!(
            "  T={:<2} {:>7.3}s  {:>9.0} 文件/秒  {:<28} 失败 {}",
            th,
            secs,
            report.throughput(),
            report.method_summary(),
            report.failures.len()
        );
        rows.push((*th, secs, report.throughput(), report.method_summary()));
    }

    if let Some(best) = rows
        .iter()
        .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
    {
        println!(
            "\n最快：T={} → {:.3}s（{:.0} 文件/秒）",
            best.0, best.1, best.2
        );
    }
    ExitCode::SUCCESS
}

// ─────────────────────────── 注册 ───────────────────────────

fn exe_path() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("fd-cli.exe"))
}

fn cmd_register() -> ExitCode {
    let exe = exe_path();
    let results = fd_cli::register(&exe);
    let mut all_ok = true;
    for (class, r) in &results {
        match r {
            Ok(()) => println!("  ✓ {class}"),
            Err(e) => {
                all_ok = false;
                println!("  ✗ {class} → {e}");
            }
        }
    }
    if all_ok {
        println!("\n右键菜单已注册（HKCU，免管理员）。多选时会在界面里聚合为一次确认。");
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn cmd_unregister() -> ExitCode {
    let results = fd_cli::unregister();
    for (class, r) in &results {
        match r {
            Ok(()) => println!("  ✓ 已移除 {class}"),
            Err(e) => println!("  ! {class} → {e}"),
        }
    }
    println!("\n右键菜单已注销。");
    ExitCode::SUCCESS
}

fn cmd_status() -> ExitCode {
    println!(
        "右键菜单注册状态：{}",
        if fd_cli::is_registered() {
            "已注册"
        } else {
            "未注册"
        }
    );
    println!("暂存队列：{}", sys::display_path(&fd_cli::queue_dir()));
    let pending = fd_cli::drain_paths().map(|v| v.len()).unwrap_or(0);
    if pending > 0 {
        println!("队列中有 {pending} 项待处理");
    }
    ExitCode::SUCCESS
}

// ─────────────────────────── 暂存队列 ───────────────────────────

fn cmd_enqueue(args: &[String]) -> ExitCode {
    let paths = collect_paths(args);
    if paths.is_empty() {
        return ExitCode::from(64);
    }
    match fd_cli::push_paths(&paths) {
        Ok(n) => {
            println!("已入队 {n} 项（等待界面聚合确认）");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("入队失败：{e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_drain() -> ExitCode {
    match fd_cli::drain_paths() {
        Ok(paths) => {
            for p in &paths {
                println!("{}", sys::display_path(p));
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("读取队列失败：{e}");
            ExitCode::from(1)
        }
    }
}

// ─────────────────────────── 工具 ───────────────────────────

fn collect_paths(args: &[String]) -> Vec<PathBuf> {
    args.iter()
        .filter(|a| !a.starts_with("--"))
        .map(PathBuf::from)
        .collect()
}

fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}
