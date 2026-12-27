import type { ReactNode } from "react";
import { Button, FooterSpacer, Sheet, SheetHeader } from "@hatoba/ui";
import { useT } from "@/i18n";
import { cx } from "@/lib/cx";
import s from "./TextSheet.module.css";

/** Shows a text word for word, such as what Hatoba sends. */
export function TextSheet({
  title,
  subtitle,
  text,
  link,
  onClose,
}: {
  title: string;
  subtitle: string;
  text: string;
  link?: ReactNode;
  onClose: () => void;
}) {
  const t = useT();
  return (
    <Sheet
      width={640}
      onClose={onClose}
      footer={
        <>
          {link}
          <FooterSpacer />
          <Button variant="primary" onClick={onClose}>
            {t("btn.close")}
          </Button>
        </>
      }
    >
      <SheetHeader title={title} subtitle={subtitle} />
      <pre className={cx(s.text, "selectable")} tabIndex={0}>
        {text}
      </pre>
    </Sheet>
  );
}
