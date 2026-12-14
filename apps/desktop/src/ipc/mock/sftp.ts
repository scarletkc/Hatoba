import type { HatobaApi } from "../api";
import type { FileEntry } from "../types";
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
export type StartTransfer = (sid: string, uploadPath: string | null, name: string, total: number) => string;

export function createSftpMock(ctx: SftpMockDeps): SftpApi & { startTransfer: StartTransfer } {
  const { emit, id } = ctx;

  const startTransfer: StartTransfer = (sid, uploadPath, name, total) => {
    const direction = uploadPath === null ? "download" : "upload";
    const tid = id("t");
    let bytes = 0;
    const rate = 3_100_000;
    const timer = setInterval(() => {
      bytes = Math.min(total, bytes + rate / 5);
      const done = bytes >= total;
      emit("transfer://progress", {
        transfer_id: tid,
        session_id: sid,
        direction,
        name,
        uploaded_path: done ? uploadPath : null,
        bytes,
        total,
        bytes_per_sec: rate,
        state: done ? "done" : "running",
        error: null,
      });
      if (done) clearInterval(timer);
    }, 200);
    transfers.set(tid, () => {
      clearInterval(timer);
      emit("transfer://progress", {
        transfer_id: tid,
        session_id: sid,
        direction,
        name,
        uploaded_path: null,
        bytes,
        total,
        bytes_per_sec: 0,
        state: "cancelled",
        error: null,
      });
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
