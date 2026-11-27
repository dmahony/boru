import { invoke } from "@tauri-apps/api/core";
import { BridgeError, type AppErrorCode } from "./room-client";

/** Membership representation returned by the room-membership IPC commands. */
export interface RoomMember {
  id: string;
  displayName: string;
  role: string;
}

export type RoomMemberRole = "owner" | "admin" | "member";

export interface CreateRoomInput { name: string }
export interface JoinRoomInput { invite: string }
export interface LeaveRoomInput { roomId: string }
export interface KickMemberInput { roomId: string; memberId: string }
export interface BanMemberInput { roomId: string; memberId: string }
export interface ChangeMemberRoleInput { roomId: string; memberId: string; role: RoomMemberRole }
export interface ListMembersInput { roomId: string }

export interface RoomActionLoading {
  createRoom: boolean;
  joinRoom: boolean;
  leaveRoom: boolean;
  kickMember: boolean;
  banMember: boolean;
  changeMemberRole: boolean;
  listMembers: boolean;
}

export interface RoomActions {
  readonly loading: Readonly<RoomActionLoading>;
  subscribe(listener: () => void): () => void;
  createRoom(input: CreateRoomInput): Promise<void>;
  joinRoom(input: JoinRoomInput): Promise<void>;
  leaveRoom(input: LeaveRoomInput): Promise<void>;
  kickMember(input: KickMemberInput): Promise<void>;
  banMember(input: BanMemberInput): Promise<void>;
  changeMemberRole(input: ChangeMemberRoleInput): Promise<void>;
  listMembers(input: ListMembersInput): Promise<RoomMember[]>;
}

const initialLoading: RoomActionLoading = {
  createRoom: false, joinRoom: false, leaveRoom: false, kickMember: false,
  banMember: false, changeMemberRole: false, listMembers: false,
};

function normalizeError(error: unknown): BridgeError {
  const message = typeof error === "string" ? error : error instanceof Error ? error.message : "Unknown desktop bridge error";
  const code = message.match(/INVALID_PARAM|NOT_FOUND|DB_ERROR|INTERNAL|CANCELLED|CONFLICT/)?.[0] as AppErrorCode | undefined;
  return new BridgeError(code ?? "UNKNOWN", message);
}

/**
 * Create the shared room-action API. The server remains authoritative: actions
 * do not mutate the room snapshot optimistically, so a failed IPC needs no
 * compensating UI write and sidebar refreshes continue through the snapshot flow.
 */
export function createRoomActions(): RoomActions {
  let loading: RoomActionLoading = { ...initialLoading };
  const inFlight: Record<keyof RoomActionLoading, number> = {
    createRoom: 0, joinRoom: 0, leaveRoom: 0, kickMember: 0,
    banMember: 0, changeMemberRole: 0, listMembers: 0,
  };
  const listeners = new Set<() => void>();
  const emit = () => { for (const listener of listeners) listener(); };

  async function run<T>(action: keyof RoomActionLoading, command: string, args?: Record<string, unknown>): Promise<T> {
    inFlight[action] += 1;
    loading = { ...loading, [action]: true };
    emit();
    try {
      return await invoke<T>(command, args);
    } catch (error) {
      throw normalizeError(error);
    } finally {
      inFlight[action] -= 1;
      loading = { ...loading, [action]: inFlight[action] > 0 };
      emit();
    }
  }

  return {
    get loading() { return loading; },
    subscribe(listener) { listeners.add(listener); return () => listeners.delete(listener); },
    createRoom: input => run("createRoom", "create_room", { request: input }),
    joinRoom: input => run("joinRoom", "join_room", { request: input }),
    leaveRoom: input => run("leaveRoom", "leave_room", { request: input }),
    kickMember: input => run("kickMember", "kick_member", { request: input }),
    banMember: input => run("banMember", "ban_member", { request: input }),
    changeMemberRole: input => run("changeMemberRole", "change_member_role", { request: input }),
    listMembers: input => run("listMembers", "list_members", { request: input }),
  };
}

/** Application-wide room actions; components should consume this API, not invoke commands. */
export const roomActions = createRoomActions();
