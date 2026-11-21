import { invoke } from "@tauri-apps/api/core";
import type {
  ApiAdapter,
  Chat,
  DirectoryEntry,
  Profile,
  Room,
  SharedFile,
  Tunnel,
} from "./adapter";

/** Production bridge: every operation is an explicit Rust command invocation. */
export const tauriAdapter: ApiAdapter = {
  listChats: () => invoke<Chat[]>("list_chats"),
  listRooms: () => invoke<Room[]>("list_rooms"),
  listDirectory: () => invoke<DirectoryEntry[]>("list_directory"),
  listFiles: () => invoke<SharedFile[]>("list_files"),
  listTunnels: () => invoke<Tunnel[]>("list_tunnels"),
  getProfile: () => invoke<Profile>("get_profile"),
};
