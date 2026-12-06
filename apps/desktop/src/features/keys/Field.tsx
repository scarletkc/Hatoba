import type { ReactNode } from "react";
import { ErrorText, HintText } from "@hatoba/ui";
import s from "./Field.module.css";

export function Field({
  label,
  htmlFor,
  hint,
  error,
  aside,
  dim,
  children,
}: {
  label: ReactNode;
  htmlFor?: string;
  hint?: ReactNode;
  error?: ReactNode;
  aside?: ReactNode;
  dim?: boolean;
  children: ReactNode;
}) {
  return (
    <div className={s.field} style={dim ? { opacity: 0.45 } : undefined}>
      <div className={s.labelLine}>
        <label className={s.label} htmlFor={htmlFor}>
          {label}
        </label>
        {aside}
      </div>
      {children}
      {error ? <ErrorText>{error}</ErrorText> : hint && <HintText>{hint}</HintText>}
    </div>
  );
}
