import { Attachment, MAX_ATTACHMENTS_PER_MESSAGE } from "@codeden/contracts";
import { RoomReplyTargetSchema } from "@codeden/contracts/bots";
import { z } from "zod";
import type { ComposerAttachment } from "@/stores/composer";
import type { PostBotRoomMessagePayload } from "./bots-api";

export function roomRequestId(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

const Pending = z.object({
  clientMessageId: z.string().regex(/^[a-f0-9]{32}$/),
  roomSendScope: z.string(),
  content: z.string(),
  sendMode: z.enum(["steer", "queue", "stop_and_send"]),
  resume: z.literal(true).optional(),
  turnSeq: z.number().int().nonnegative().optional(),
  replyTarget: RoomReplyTargetSchema.optional(),
  attachments: z.array(Attachment).max(MAX_ATTACHMENTS_PER_MESSAGE).optional(),
});

export function restoredAttachments(payload: PostBotRoomMessagePayload): ComposerAttachment[] {
  return (payload.attachments ?? []).map((attachment, index) => {
    const id = `${payload.clientMessageId}-${index}`;
    const name = attachment.name ?? "";
    const data = attachment.source?.type === "base64" ? attachment.source.data : undefined;
    if (attachment.type === "file") {
      return {
        id,
        name,
        type: attachment.type,
        path: attachment.path,
        ...(attachment.mediaType ? { mediaType: attachment.mediaType } : {}),
        ...(data !== undefined ? { data } : {}),
      };
    }
    if (data === undefined) throw new Error("첨부 이미지를 복원할 수 없어요.");
    return {
      id,
      name,
      type: attachment.type,
      mediaType: attachment.mediaType,
      data,
      previewUrl: `data:${attachment.mediaType};base64,${data}`,
    };
  });
}

const table = "pending";
const slotPrefix = "room-outbox:";
const encoder = new TextEncoder();

async function access<T>(
  mode: IDBTransactionMode,
  issue: (store: IDBObjectStore) => IDBRequest<T>,
): Promise<T> {
  const opened = Promise.withResolvers<IDBDatabase>();
  const open = indexedDB.open("room-outbox", 1);
  open.onupgradeneeded = () => open.result.createObjectStore(table).createIndex("saved", "saved");
  open.onerror = () => opened.reject(open.error);
  open.onsuccess = () => opened.resolve(open.result);
  const db = await opened.promise;
  try {
    const completed = Promise.withResolvers<T>();
    const tx = db.transaction(table, mode);
    const store = tx.objectStore(table);
    const request = issue(store);
    tx.oncomplete = () => completed.resolve(request.result);
    tx.onabort = () => completed.reject(tx.error);
    if (mode === "readwrite") {
      const expired = store
        .index("saved")
        .openKeyCursor(IDBKeyRange.upperBound(Date.now() - 7 * 24 * 3600_000));
      expired.onsuccess = () => {
        const cursor = expired.result;
        if (!cursor) return;
        store.delete(cursor.primaryKey);
        cursor.continue();
      };
    }
    return await completed.promise;
  } finally {
    db.close();
  }
}

export interface RoomOutbox {
  read(): Promise<PostBotRoomMessagePayload | null>;
  save(payload: PostBotRoomMessagePayload): Promise<void>;
  clear(clientMessageId: string, confirmed: boolean): void;
}

export async function openRoomOutbox(scope: string): Promise<RoomOutbox> {
  const scopeHash = await crypto.subtle.digest("SHA-256", encoder.encode(scope));
  const pointer =
    slotPrefix +
    Array.from(new Uint8Array(scopeHash), (byte) => byte.toString(16).padStart(2, "0")).join("");
  const keyFor = async (slot: string) => {
    const bits = await crypto.subtle.digest(
      "SHA-256",
      encoder.encode(`room-request-v1:${slot}:${scope}`),
    );
    return crypto.subtle.importKey("raw", bits, "AES-GCM", false, ["encrypt", "decrypt"]);
  };
  return {
    async read(): Promise<PostBotRoomMessagePayload | null> {
      const slot = sessionStorage.getItem(pointer);
      if (!slot) return null;
      const record = await access("readonly", (store) => store.get(slot));
      if (!record) {
        if (sessionStorage.getItem(pointer) === slot) sessionStorage.removeItem(pointer);
        return null;
      }
      const key = await keyFor(slot);
      const bytes = await crypto.subtle.decrypt(
        { name: "AES-GCM", iv: record.iv },
        key,
        record.cipher,
      );
      const payload = Pending.parse(JSON.parse(new TextDecoder().decode(bytes)));
      if (payload.roomSendScope !== scope || payload.clientMessageId !== slot)
        throw new Error("전송 계정이 바뀌었어요.");
      return payload;
    },
    async save(payload: PostBotRoomMessagePayload) {
      const slot = payload.clientMessageId;
      const key = await keyFor(slot);
      const iv = crypto.getRandomValues(new Uint8Array(12));
      const cipher = await crypto.subtle.encrypt(
        { name: "AES-GCM", iv },
        key,
        encoder.encode(JSON.stringify(payload)),
      );
      await access("readwrite", (store) => store.put({ iv, cipher, saved: Date.now() }, slot));
      sessionStorage.setItem(pointer, slot);
    },
    clear(slot, confirmed) {
      if (sessionStorage.getItem(pointer) === slot) sessionStorage.removeItem(pointer);
      if (confirmed) {
        void access("readwrite", (store) => store.delete(slot)).catch(() => {
          console.warn("확인된 전송 기록을 정리하지 못했어요.");
        });
      }
    },
  };
}
