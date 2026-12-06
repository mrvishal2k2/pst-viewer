import type { CSSProperties } from "react";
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
      style={
        {
          width: size,
          height: size,
          fontSize: Math.max(11, Math.round(size * 0.36)),
          "--avatar-hue": String(hue),
        } as CSSProperties
      }
      aria-hidden="true"
    >
      {initials(name)}
    </span>
  );
}
