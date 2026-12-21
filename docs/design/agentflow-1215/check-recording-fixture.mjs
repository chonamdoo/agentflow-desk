import assert from "node:assert/strict";

async function readComposerState(frame, composer) {
  const draft = composer.locator("textarea:visible").first();
  await draft.waitFor();
  const attachments = frame.locator(".att-chip:visible");
  return {
    draft: await draft.inputValue(),
    attachments: await attachments.allInnerTexts()
  };
}

export async function assertComposerState(frame, composer, expected, label) {
  const actual = await readComposerState(frame, composer);
  assert.equal(actual.draft, expected.draft, label + " draft");
  assert.equal(actual.attachments.length, 2, label + " attachments count");
  assert.deepEqual(actual.attachments, expected.attachments, label + " attachments");
  assert.equal(JSON.stringify(actual), JSON.stringify(expected), label + " state");
}

export async function cancelRecordingFixture(frame, label) {
  const composer = frame.locator(".af-entry:visible").first();
  await composer.waitFor();
  const recBar = composer.locator(".af-rec-bar:visible");
  await recBar.first().waitFor();
  assert.equal(await recBar.count(), 1, label + " recording bar");
  const cancelRec = recBar.getByRole("button", { name: "녹음 취소", exact: true });
  const stopRec = recBar.getByRole("button", { name: "녹음 중지", exact: true });
  const sendRec = recBar.getByRole("button", { name: "보내기", exact: true });
  const waveform = composer.locator(".af-rec-bar .af-rec-wave:visible");
  await cancelRec.waitFor();
  await stopRec.waitFor();
  await sendRec.waitFor();
  await waveform.first().waitFor();
  assert.equal(await cancelRec.count(), 1, label + " cancel recording");
  assert.equal(await stopRec.count(), 1, label + " stop recording");
  assert.equal(await sendRec.count(), 1, label + " send recording");
  assert.equal(await recBar.locator("button:visible").count(), 3, label + " recording bar buttons");
  assert.equal(await recBar.locator(".att-chip:visible").count(), 0, label + " no attachment chips in recording bar");
  assert((await waveform.count()) >= 1, label + " waveform");
  assert.equal(await composer.locator(".af-bar:visible").count(), 0, label + " toolbar hidden while recording");
  assert.equal(await composer.locator(".af-comp-model:visible").count(), 0, label + " model hidden while recording");
  assert.equal(await composer.locator('[data-action="composer-stop"]:visible').count(), 0, label + " stop hidden while recording");
  const before = await readComposerState(frame, composer);
  assert.equal(before.attachments.length, 2, label + " attachments before cancel");
  await cancelRec.click();
  await composer.locator(".af-bar:visible").first().waitFor();
  await recBar.waitFor({ state: "hidden" });
  await cancelRec.waitFor({ state: "hidden" });
  await stopRec.waitFor({ state: "hidden" });
  await sendRec.waitFor({ state: "hidden" });
  assert.equal(await waveform.count(), 0, label + " waveform hidden after cancel");
  await assertComposerState(frame, composer, before, label + " after cancel");
  const answerStop = composer.locator('[data-action="composer-stop"]:visible');
  await answerStop.first().waitFor();
  assert.equal(await answerStop.count(), 1, label + " answer stop restored");
  return before;
}
