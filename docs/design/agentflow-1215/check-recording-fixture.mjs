import assert from "node:assert/strict";

const DELETE_SUFFIX = " 첨부 삭제";

async function readComposerState(frame, composer) {
  const draft = composer.locator("textarea:visible").first();
  await draft.waitFor();
  const attachments = await frame.locator(".att-chip:visible").evaluateAll((chips, suffix) => {
    return chips.map((chip) => {
      const labels = [...chip.querySelectorAll("button[aria-label]")]
        .map((btn) => (btn.getAttribute("aria-label") || "").trim())
        .filter((text) => text.endsWith(suffix));
      if (labels.length !== 1) return "";
      return labels[0].slice(0, -suffix.length).trim();
    });
  }, DELETE_SUFFIX);
  return {
    draft: await draft.inputValue(),
    attachments
  };
}

function assertComposerInvariants(state, label) {
  assert.equal(typeof state.draft, "string", label + " draft type");
  assert.ok(state.draft.trim().length > 0, label + " nonempty draft");
  assert.equal(state.attachments.length, 2, label + " attachments count");
  for (const id of state.attachments) {
    assert.ok(id.length > 0, label + " attachment identity");
  }
  assert.equal(new Set(state.attachments).size, 2, label + " distinct attachments");
}

export async function assertComposerState(frame, composer, expected, label) {
  assertComposerInvariants(expected, label + " expected");
  const actual = await readComposerState(frame, composer);
  assertComposerInvariants(actual, label);
  assert.deepEqual(actual, expected, label + " state");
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
  assert.equal(await waveform.count(), 1, label + " waveform");
  const waveformMetrics = await waveform.evaluate((el) => {
    const isVisiblePainted = (node) => {
      const style = window.getComputedStyle(node);
      if (style.display === "none" || style.visibility === "hidden") return false;
      if (Number.parseFloat(style.opacity || "1") <= 0) return false;
      const rect = node.getBoundingClientRect();
      return rect.width > 0 && rect.height > 0;
    };
    const paintedChildren = [...el.querySelectorAll("*")].filter(isVisiblePainted).length;
    return {
      painted: isVisiblePainted(el),
      paintedChildren
    };
  });
  assert.ok(waveformMetrics.painted, label + " waveform painted");
  assert.ok(waveformMetrics.paintedChildren > 0, label + " waveform children painted");
  assert.equal(await composer.locator(".af-bar:visible").count(), 0, label + " toolbar hidden while recording");
  assert.equal(await composer.locator(".af-comp-model:visible").count(), 0, label + " model hidden while recording");
  assert.equal(await composer.locator('[data-af-stop]:visible').count(), 0, label + " stop hidden while recording");
  const before = await readComposerState(frame, composer);
  assertComposerInvariants(before, label + " before cancel");
  await cancelRec.click();
  await composer.locator(".af-bar:visible").first().waitFor();
  await recBar.waitFor({ state: "hidden" });
  await cancelRec.waitFor({ state: "hidden" });
  await stopRec.waitFor({ state: "hidden" });
  await sendRec.waitFor({ state: "hidden" });
  assert.equal(await waveform.count(), 0, label + " waveform hidden after cancel");
  const primary = composer.locator('[data-action="composer-send"]:visible');
  await primary.first().waitFor();
  assert.equal(await primary.count(), 1, label + " one primary button restored");
  assert.equal(await composer.locator('[data-af-stop]:visible').count(), 0, label + " draft keeps send instead of stop");
  await assertComposerState(frame, composer, before, label + " after cancel");
  return before;
}
