import type { Attachment } from "@codeden/contracts";
import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { UserMessage } from "@/components/thread/messages";
import { renderWithClient } from "./utils";

const message = (attachments: Attachment[]) => (
  <UserMessage
    item={{
      id: "u1",
      kind: "user_message",
      status: "completed",
      input: { text: "see attached", attachments },
    }}
  />
);

describe("user message attachments", () => {
  it("loads a stored image from its artifact", () => {
    const { client } = renderWithClient(
      message([
        {
          type: "image",
          mediaType: "image/png",
          name: "image.png",
          source: { type: "artifact", artifactId: "art-1" },
        },
      ]),
    );
    const img = screen.getByRole("img", { name: "image.png" });
    expect(img.getAttribute("src")).toBe(client.artifactUrl("art-1"));
    // The thumbnail opens the in-app viewer rather than navigating to the artifact.
    expect(img.closest("button")?.getAttribute("aria-label")).toBe("View image.png");
  });

  it("shows an image the server could not map to an artifact as a file name", () => {
    renderWithClient(
      message([
        { type: "image", mediaType: "image/png", source: { type: "path", path: "photo.png" } },
      ]),
    );
    expect(screen.queryByRole("img")).toBeNull();
    expect(screen.getByText("photo.png")).toBeTruthy();
  });

  it("truncates a long file name and keeps the full name on hover", () => {
    const name = `${"very-long-screenshot-name-".repeat(6)}.png`;
    renderWithClient(message([{ type: "file", path: `src/${name}`, name }]));
    const label = screen.getByText(name);
    expect(label.className).toContain("truncate");
    expect(label.closest("[title]")?.getAttribute("title")).toBe(name);
    expect(label.closest("a")).toBeNull();
  });

  it("renders artifact-backed file chips as links and wraps long unbroken user text", () => {
    const { client } = renderWithClient(
      <UserMessage
        item={{
          id: "u2",
          kind: "user_message",
          status: "completed",
          input: {
            text: `https://example.com/${"a".repeat(120)}`,
            attachments: [
              {
                type: "file",
                path: "report.pdf",
                name: "report.pdf",
                source: { type: "artifact", artifactId: "art-pdf-1" },
              },
            ],
          },
        }}
      />,
    );
    const link = screen.getByRole("link", { name: "report.pdf" });
    expect(link.getAttribute("href")).toBe(client.artifactUrl("art-pdf-1"));
    expect(link.getAttribute("target")).toBe("_blank");
    const bubble = screen.getByText(/^https:\/\/example\.com\//);
    expect(bubble.className).toContain("break-words");
    expect(bubble.className).toContain("[overflow-wrap:anywhere]");
  });

  it("renders artifact-backed .mp4 video attachments as clickable FileChip links", () => {
    const { client } = renderWithClient(
      message([
        {
          type: "file",
          path: "recording.mp4",
          name: "recording.mp4",
          mediaType: "video/mp4",
          source: { type: "artifact", artifactId: "art-mp4-1" },
        },
      ]),
    );
    const link = screen.getByRole("link", { name: "recording.mp4" });
    expect(link.getAttribute("href")).toBe(client.artifactUrl("art-mp4-1"));
    expect(link.getAttribute("target")).toBe("_blank");
  });

  it("renders artifact-backed audio and office attachments as clickable FileChip links", () => {
    const { client } = renderWithClient(
      message([
        {
          type: "file",
          path: "memo.mp3",
          name: "memo.mp3",
          mediaType: "audio/mpeg",
          source: { type: "artifact", artifactId: "art-mp3-1" },
        },
        {
          type: "file",
          path: "spec.docx",
          name: "spec.docx",
          mediaType: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
          source: { type: "artifact", artifactId: "art-docx-1" },
        },
      ]),
    );
    expect(screen.getByRole("link", { name: "memo.mp3" }).getAttribute("href")).toBe(
      client.artifactUrl("art-mp3-1"),
    );
    expect(screen.getByRole("link", { name: "spec.docx" }).getAttribute("href")).toBe(
      client.artifactUrl("art-docx-1"),
    );
  });
});
