import type { HatobaApi } from "../api";
import type { FileEntry, TransferProgressEvent } from "../types";
import * as D from "./data";
import { delay, type MockDeps } from "./shared";

type SftpApi = Pick<
  HatobaApi,
  | "sftp_home"
  | "sftp_list"
  | "sftp_stat"
  | "sftp_download"
  | "sftp_download_into"
  | "sftp_upload"
  | "sftp_rename"
  | "sftp_remove"
  | "sftp_mkdir"
  | "transfer_cancel"
>;

export type SftpMockDeps = Pick<MockDeps, "emit" | "id">;
export type StartTransfer = (
  sid: string,
  uploadPath: string | null,
  name: string,
  total: number,
  queued?: boolean,
) => string;

export function createSftpMock(ctx: SftpMockDeps): SftpApi & { startTransfer: StartTransfer } {
  const { emit, id } = ctx;

  // As in the app, the panel's transfers run one at a time per session, in the order they started,
  // and an edited file's open and save run at once.
  const queues = new Map<string, (() => void)[]>();
  const leave = (sid: string, run: () => void) => {
    const queue = queues.get(sid) ?? [];
    const at = queue.indexOf(run);
    if (at < 0) return;
    queue.splice(at, 1);
    if (queue.length === 0) queues.delete(sid);
    else if (at === 0) queue[0]();
  };

  const startTransfer: StartTransfer = (sid, uploadPath, name, total, queued = true) => {
    const direction = uploadPath === null ? "download" : "upload";
    const tid = id("t");
    let bytes = 0;
    let started = false;
    let timer: ReturnType<typeof setInterval> | undefined;
    const rate = 3_100_000;
    const send = (state: TransferProgressEvent["state"], bytesPerSec: number) =>
      emit("transfer://progress", {
        transfer_id: tid,
        session_id: sid,
        direction,
        name,
        uploaded_path: state === "done" ? uploadPath : null,
        bytes,
        total: started ? total : 0,
        bytes_per_sec: bytesPerSec,
        state,
        error: null,
      });
    const run = () => {
      started = true;
      send("running", 0);
      timer = setInterval(() => {
        bytes = Math.min(total, bytes + rate / 5);
        const done = bytes >= total;
        send(done ? "done" : "running", rate);
        if (done) {
          clearInterval(timer);
          leave(sid, run);
        }
      }, 200);
    };
    if (queued) {
      send("waiting", 0);
      const queue = queues.get(sid) ?? [];
      queues.set(sid, queue);
      queue.push(run);
      if (queue.length === 1) run();
    } else {
      run();
    }
    transfers.set(tid, () => {
      clearInterval(timer);
      send("cancelled", 0);
      leave(sid, run);
    });
    return tid;
  };

  return {
    startTransfer,
    sftp_home: async () => "/srv/api",
    sftp_stat: async () => ({ is_dir: true, size: 0, modified: MOCK_DIR_MODIFIED }),
    sftp_list: async (_sid, path) => {
      await delay(120);
      const entries: FileEntry[] =
        path === "/srv/api"
          ? D.API_FILES
          : path === "/home/deploy"
            ? D.HOME_FILES
            : [
                {
                  name: "README",
                  path: `${path.replace(/\/$/, "")}/README`,
                  is_dir: false,
                  is_symlink: false,
                  size: 120,
                  modified: Date.now(),
                  permissions: "-rw-r--r--",
                },
              ];
      return {
        entries,
        stat: { is_dir: true, size: 0, modified: MOCK_DIR_MODIFIED },
      };
    },
    sftp_download: async (sid, remote) => startTransfer(sid, null, remote.split("/").pop() ?? remote, 18_400_000),
    sftp_download_into: async (sid, remote) => startTransfer(sid, null, remote.split("/").pop() ?? remote, 18_400_000),
    sftp_upload: async (sid, local, dir) => {
      const name = local.split(/[\\/]/).pop() ?? local;
      return startTransfer(sid, `${dir.replace(/\/$/, "")}/${name}`, name, 61_600_000);
    },
    sftp_rename: async () => {},
    sftp_remove: async () => {},
    sftp_mkdir: async () => {},
    transfer_cancel: async (tid) => {
      transfers.get(tid)?.();
    },
  };
}

const MOCK_DIR_MODIFIED = Date.now();
const transfers = new Map<string, () => void>();
