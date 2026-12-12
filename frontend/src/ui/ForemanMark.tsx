/** The Foreman mark: four corner brackets around a layer line, in the text colour. */
export default function ForemanMark({ size, className }: { size: number; className?: string }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="3 3 34 34"
      fill="none"
      stroke="currentColor"
      strokeWidth="4"
      strokeLinecap="square"
      aria-hidden="true"
      className={className}
    >
      <path d="M7 11V5h11M33 11V5H22M7 29v6h11M33 29v6H22M13 20h14" />
    </svg>
  );
}
