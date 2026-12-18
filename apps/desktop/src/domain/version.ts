/** 语义化版本工具（与 Rust 侧 update::is_newer_version 保持同一判定口径）。 */

export function normalizeVersion(raw: string): string {
  return raw.trim().replace(/^[vV]/, "");
}

type ParsedVersion = { major: number; minor: number; patch: number; prerelease: string };

function parse(input: string): ParsedVersion | null {
  const value = normalizeVersion(input).split("+")[0];
  const [core, prerelease = ""] = value.split("-", 2) as [string, string?];
  const parts = core.split(".");
  if (parts.length !== 3) return null;
  const nums = parts.map((p) => (/^\d+$/.test(p) ? Number(p) : NaN));
  if (nums.some(Number.isNaN)) return null;
  return { major: nums[0], minor: nums[1], patch: nums[2], prerelease };
}

/** 返回 -1 / 0 / 1；无法解析的版本视为最小。 */
export function compareVersions(a: string, b: string): number {
  const pa = parse(a);
  const pb = parse(b);
  if (!pa && !pb) return 0;
  if (!pa) return -1;
  if (!pb) return 1;
  for (const key of ["major", "minor", "patch"] as const) {
    if (pa[key] !== pb[key]) return pa[key] > pb[key] ? 1 : -1;
  }
  // 正式版高于同号预发布版
  if (pa.prerelease === pb.prerelease) return 0;
  if (!pa.prerelease) return 1;
  if (!pb.prerelease) return -1;
  return pa.prerelease > pb.prerelease ? 1 : -1;
}

export function isNewerVersion(remote: string, current: string): boolean {
  return compareVersions(remote, current) > 0;
}
