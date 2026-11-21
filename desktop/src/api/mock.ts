import type { ApiAdapter } from "./adapter";

/** Stable fixtures for browser-only design and tests. No filesystem or network access. */
export const mockAdapter: ApiAdapter = {
  async listChats() {
    return [
      { id: "chat-ada", name: "Ada Lovelace", unread: 2 },
      { id: "chat-grace", name: "Grace Hopper", unread: 0 },
    ];
  },
  async listRooms() {
    return [
      { id: "room-lab", name: "Research Lab", members: 8 },
      { id: "room-design", name: "Design", members: 4 },
    ];
  },
  async listDirectory() {
    return [
      { id: "peer-ada", name: "Ada Lovelace", status: "online" },
      { id: "peer-grace", name: "Grace Hopper", status: "offline" },
    ];
  },
  async listFiles() {
    return [{ id: "file-notes", name: "project-notes.md", size: "12 KB" }];
  },
  async listTunnels() {
    return [{ id: "tunnel-dev", name: "Development", status: "connected" }];
  },
  async getProfile() {
    return { displayName: "Boru User", peerId: "boru:demo-peer-id" };
  },
};
