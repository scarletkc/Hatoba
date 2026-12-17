import { Icon, Tooltip } from "@hatoba/ui";
import { cx } from "./cx";
import s from "./OsIcon.module.css";

const OS_NAMES = new Map([
  ["ubuntu", "Ubuntu"],
  ["debian", "Debian"],
  ["raspbian", "Raspbian"],
  ["freebsd", "FreeBSD"],
  ["netbsd", "NetBSD"],
  ["windows", "Windows"],
]);

function Glyph({ os, icon }: { os: string | null; icon?: string }) {
  if (icon) return <Icon name={icon} className={s.server} />;
  if (os === "windows") return <Icon name="windows-logo" fill className={s.windows} />;
  if (os !== null && OS_NAMES.has(os)) return <span className={cx(s.logo, s[os])} />;
  return <Icon name="hard-drives" className={s.server} />;
}

export function OsIcon({ os, badge, icon }: { os: string | null; badge: string; icon?: string }) {
  const name = os === null ? undefined : OS_NAMES.get(os);
  const shown = (
    <span className={s.root} role={name ? "img" : undefined} aria-hidden={name ? undefined : true}>
      <span className={s.glyph}>
        <Glyph os={os} icon={icon} />
      </span>
      <span className={s.badge} style={{ background: badge }} />
    </span>
  );
  return name ? <Tooltip label={name}>{shown}</Tooltip> : shown;
}
