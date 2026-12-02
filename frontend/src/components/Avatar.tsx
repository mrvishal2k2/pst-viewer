import { avatarHue, initials } from "../lib/format";

interface Props {
  name: string;
  size?: number;
  className?: string;
}

export function Avatar({ name, size = 36, className = "" }: Props) {
  const hue = avatarHue(name || "?");
  return (
    <span
      className={`avatar ${className}`}
      style={{
        width: size,
        height: size,
        fontSize: Math.max(10, Math.round(size * 0.36)),
        background: `hsl(${hue} 62% 92%)`,
        color: `hsl(${hue} 55% 32%)`,
      }}
      aria-hidden="true"
    >
      {initials(name)}
    </span>
  );
}
