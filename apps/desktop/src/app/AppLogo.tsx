import { cx } from "@/lib/cx";
import s from "./AppLogo.module.css";

export function AppLogo({ className }: { className?: string }) {
  return <div aria-hidden className={cx(s.appLogo, className)} />;
}
