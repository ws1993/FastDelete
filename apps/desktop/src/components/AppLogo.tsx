import { useId } from "react";

/** 品牌矢量标志（顶栏与「关于」弹窗共用；SVG 源图见仓库 assets/app-icon.svg）。 */
export default function AppLogo({ size = 28 }: { size?: number }) {
  const gradientId = useId();
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 64 64"
      role="img"
      aria-label="快速删除标志"
      style={{ flex: "0 0 auto", display: "block" }}
    >
      <defs>
        <linearGradient id={gradientId} x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stopColor="#4c8dff" />
          <stop offset="1" stopColor="#22d3ee" />
        </linearGradient>
      </defs>
      <rect x="2" y="2" width="60" height="60" rx="15" fill={`url(#${gradientId})`} />
      <path d="M37 7 L16 36 H29 L26 57 L48 25 H34 Z" fill="#ffffff" />
    </svg>
  );
}
