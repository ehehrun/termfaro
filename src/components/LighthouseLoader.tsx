import "./LighthouseLoader.css";

const beam = "M16 13L27 9.5V16.5Z";

export function LighthouseLoader({ size }: { size: number }) {
  return (
    <svg
      className="lighthouse-loader"
      width={size}
      height={size}
      viewBox="0 0 32 32"
      fill="none"
      aria-hidden="true"
      focusable="false"
    >
      <rect x="1" y="1" width="30" height="30" rx="7" fill="#17273D" />
      <path
        className="lighthouse-loader-beam lighthouse-loader-beam-back"
        d={beam}
        fill="#FFE2A4"
        opacity=".74"
      />
      <path d="M13 15H19L21 25H11Z" fill="#FFF2DC" />
      <path d="M12.2 19H19.8L20.4 22H11.6Z" fill="#F5654C" />
      <rect x="12" y="10" width="8" height="6" rx="1.2" fill="#FFF2DC" />
      <path d="M13 11.5H19V14.5H13Z" fill="#17273D" />
      <path d="M10.5 11L16 6L21.5 11Z" fill="#F5654C" />
      <path
        d="M10 25H22"
        stroke="#D8E5F0"
        strokeWidth="2"
        strokeLinecap="round"
      />
      <g className="lighthouse-loader-light-front" fill="#FFE2A4" opacity="0">
        <path className="lighthouse-loader-beam" d={beam} />
        <circle cx="16" cy="13" r="2.7" opacity=".67" />
      </g>
      <circle cx="16" cy="13" r="1.35" fill="#FFF2DC" />
    </svg>
  );
}
