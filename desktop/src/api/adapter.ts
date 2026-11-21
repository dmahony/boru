export type Chat = { id: string; name: string; unread: number };
export type Room = { id: string; name: string; members: number };
export type DirectoryEntry = {
  id: string;
  name: string;
  status: "online" | "offline";
};
export type SharedFile = { id: string; name: string; size: string };
export type Tunnel = {
  id: string;
  name: string;
  status: "connected" | "stopped";
};
export type Profile = { displayName: string; peerId: string };

export interface ApiAdapter {
  listChats(): Promise<Chat[]>;
  listRooms(): Promise<Room[]>;
  listDirectory(): Promise<DirectoryEntry[]>;
  listFiles(): Promise<SharedFile[]>;
  listTunnels(): Promise<Tunnel[]>;
  getProfile(): Promise<Profile>;
}
