import { useId } from "react";

/** 品牌矢量标志（顶栏与「关于」弹窗共用；SVG 源图见仓库 assets/app-icon.svg）。 */
export default function AppLogo({ size = 28 }: { size?: number }) {
  const uid = useId();
  const bgId = `${uid}-bg`;
  const bladeId = `${uid}-blade`;
  const stripId = `${uid}-strip`;

  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 96 96"
      role="img"
      aria-label="快速删除标志"
      style={{ flex: "0 0 auto", display: "block" }}
    >
      <defs>
        <linearGradient id={bgId} x1="8" y1="6" x2="88" y2="90" gradientUnits="userSpaceOnUse">
          <stop offset="0" stopColor="#323B4D" />
          <stop offset="1" stopColor="#1D222E" />
        </linearGradient>
        <linearGradient id={bladeId} x1="14" y1="49" x2="82" y2="49" gradientUnits="userSpaceOnUse">
          <stop offset="0" stopColor="#FF5C61" />
          <stop offset="1" stopColor="#D9232C" />
        </linearGradient>
        <linearGradient id={stripId} x1="48" y1="56" x2="48" y2="83" gradientUnits="userSpaceOnUse">
          <stop offset="0" stopColor="#FFFFFF" />
          <stop offset="1" stopColor="#CBD5E1" />
        </linearGradient>
      </defs>
      <rect x="4" y="4" width="88" height="88" rx="22" fill={`url(#${bgId})`} />
      <rect x="5" y="5" width="86" height="86" rx="21" fill="none" stroke="#5B6882" strokeWidth="2" />
      <path d="M33 14.5 H55.5 L67 26 V46.5 H29 V18.5 C29 16.3 30.8 14.5 33 14.5 Z" fill="#FFFFFF" />
      <path d="M55.5 14.5 V23 C55.5 24.7 56.8 26 58.5 26 H67 Z" fill="#A5B4CB" />
      <rect x="35" y="29" width="17" height="3.6" rx="1.8" fill="#CBD5E1" />
      <rect x="35" y="36" width="25" height="3.6" rx="1.8" fill="#CBD5E1" />
      <rect x="24" y="52.5" width="48" height="4.5" rx="2.25" fill="#0D1017" />
      <g transform="rotate(3.5 33.5 53)">
        <rect x="29" y="51" width="9" height="24" rx="3" fill={`url(#${stripId})`} />
      </g>
      <rect x="43.5" y="51" width="9" height="31" rx="3" fill={`url(#${stripId})`} />
      <g transform="rotate(-3.5 62.5 53)">
        <rect x="58" y="51" width="9" height="20" rx="3" fill={`url(#${stripId})`} />
      </g>
      <rect x="24" y="53.5" width="48" height="3" fill="rgba(13,16,23,0.42)" />
      <rect x="14" y="45" width="68" height="9" rx="4.5" fill={`url(#${bladeId})`} />
    </svg>
  );
}
