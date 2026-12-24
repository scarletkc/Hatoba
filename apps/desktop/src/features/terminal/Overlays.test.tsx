import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { appError } = await import("@/ipc/api");
const { DeviceErrorCard } = await import("./Overlays");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it("tells the port of a device that refused apart from its IPv6 address", () => {
  const host = document.createElement("div");
  const root = createRoot(host);
  act(() =>
    root.render(
      <DeviceErrorCard
        name="switch"
        telnetTarget={{ address: "fe80::1", port: 23 }}
        error={appError("ssh", "", { ssh_kind: "refused" })}
        onRetry={() => {}}
        onEdit={null}
        onChoosePort={null}
      />,
    ),
  );
  expect(host.textContent).toContain("[fe80::1]:23");
  act(() => root.unmount());
});
