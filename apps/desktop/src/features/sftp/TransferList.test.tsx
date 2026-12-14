import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it } from "vitest";
import { useTransfers, type TransferItem } from "@/session/transfers";
import { TransferList } from "./TransferList";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
  useTransfers.setState({ items: [] });
});

function item(patch: Partial<TransferItem>): TransferItem {
  return {
    transfer_id: "t1",
    session_id: "s1",
    direction: "upload",
    name: "archive.tar.gz",
    bytes: 0,
    total: 100,
    bytes_per_sec: 10,
    state: "running",
    error: null,
    uploaded_path: null,
    fading: false,
    ...patch,
  };
}

describe("TransferList progress bar", () => {
  it("positions the fill with translateX and clamps out-of-range ratios", () => {
    useTransfers.setState({
      items: [
        item({ transfer_id: "t0", bytes: 0, total: 100 }),
        item({ transfer_id: "t40", bytes: 40, total: 100 }),
        item({ transfer_id: "t100", bytes: 150, total: 100 }),
        item({ transfer_id: "tdone", bytes: 0, total: 0, state: "done" }),
      ],
    });

    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    act(() => root.render(<TransferList sessionId="s1" />));
    unmount = () => {
      root.unmount();
      host.remove();
    };

    const bars = [...host.querySelectorAll<HTMLElement>('[role="progressbar"]')];
    expect(bars.map((b) => b.getAttribute("aria-valuenow"))).toEqual(["0", "40", "100", "100"]);
    expect(bars.map((b) => (b.firstElementChild as HTMLElement).style.transform)).toEqual([
      "translateX(-100%)",
      "translateX(-60%)",
      "translateX(0%)",
      "translateX(0%)",
    ]);
    for (const b of bars) {
      expect((b.firstElementChild as HTMLElement).style.width).toBe("");
    }
  });
});
