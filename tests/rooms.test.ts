import { assert, assertEquals, assertRejects } from "@std/assert";
import { MemoryRoomStore, RoomStoreError, type SavedRoom } from "../host/rooms/store.ts";

function room(id: string, savedAt: number): SavedRoom {
  return {
    id,
    name: `room ${id}`,
    savedAt,
    features: {
      planes: [{
        kind: "wall",
        center: { x: 0, y: 1.2, z: -2 },
        orientation: { x: 0, y: 0, z: 0, w: 1 },
        width: 4,
        height: 2.4,
      }],
    },
    anchorHandle: null,
    layouts: { spatial: new Uint8Array([1, 2, 3]) },
    apps: [
      { appId: "counter#1", name: "counter", world: "app", state: new Uint8Array([7]) },
      { appId: "clock#1", name: "clock", world: "timed-app", state: null },
    ],
  };
}

Deno.test("a room put in comes back out the same", async () => {
  const store = new MemoryRoomStore();
  await store.put(room("a", 1));
  assertEquals(await store.get("a"), room("a", 1));
});

Deno.test("an unknown room is undefined", async () => {
  assertEquals(await new MemoryRoomStore().get("nope"), undefined);
});

Deno.test("put replaces the room with the same id", async () => {
  const store = new MemoryRoomStore();
  await store.put(room("a", 1));
  await store.put({ ...room("a", 2), name: "renamed" });
  assertEquals((await store.get("a"))?.name, "renamed");
  assertEquals((await store.list()).length, 1);
});

Deno.test("list gives summaries, most recently saved first", async () => {
  const store = new MemoryRoomStore();
  await store.put(room("old", 1));
  await store.put(room("new", 3));
  await store.put(room("mid", 2));
  assertEquals(await store.list(), [
    { id: "new", name: "room new", savedAt: 3 },
    { id: "mid", name: "room mid", savedAt: 2 },
    { id: "old", name: "room old", savedAt: 1 },
  ]);
});

Deno.test("delete removes the room and says whether there was one", async () => {
  const store = new MemoryRoomStore();
  await store.put(room("a", 1));
  assert(await store.delete("a"));
  assert(!await store.delete("a"));
  assertEquals(await store.get("a"), undefined);
  assertEquals(await store.list(), []);
});

Deno.test("changing a room after put or get does not change what is saved", async () => {
  const store = new MemoryRoomStore();
  const saved = room("a", 1);
  await store.put(saved);
  saved.apps.pop();
  saved.layouts.spatial[0] = 99;

  const read = await store.get("a");
  assert(read);
  read.features.planes[0].width = 0;
  read.apps[0].state![0] = 0;

  assertEquals(await store.get("a"), room("a", 1));
});

Deno.test("bad rooms are rejected and leave the store unchanged", async () => {
  const store = new MemoryRoomStore();
  await assertRejects(() => store.put(room("", 1)), RoomStoreError);
  await assertRejects(() => store.put(room("a", NaN)), RoomStoreError);
  const twice = room("a", 1);
  twice.apps[1].appId = twice.apps[0].appId;
  await assertRejects(() => store.put(twice), RoomStoreError, "twice");
  const blank = room("a", 1);
  blank.apps[0].appId = "";
  await assertRejects(() => store.put(blank), RoomStoreError);
  const furnished = room("a", 1);
  // A table, say, as the hardware reports it: kind "other". The type does not allow it.
  furnished.features.planes.push({ ...furnished.features.planes[0], kind: "other" as "wall" });
  await assertRejects(() => store.put(furnished), RoomStoreError, "other");
  assertEquals(await store.list(), []);
});
