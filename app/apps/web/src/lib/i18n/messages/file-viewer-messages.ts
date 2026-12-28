import type { UiLanguage } from "@codeden/contracts";
import { useCallback } from "react";
import { useLocaleStore } from "@/stores/locale";

const koFileViewerMessages = {
  preview: "미리보기",
  source: "소스",
  openFullScreen: "크게 보기",
  download: "내려받기",
  share: "공유",
  close: "닫기",
  back: "뒤로",
  reload: "다시 열기",
  cancel: "취소",
  viewSourceReadOnly: "읽기 전용 소스 보기",
  previousFile: "이전 파일",
  nextFile: "다음 파일",
  zoomIn: "확대",
  zoomOut: "축소",
  zoomReset: "화면에 맞추기",
  fit: "맞춤",
  findPlaceholder: "파일 안에서 찾기",
  findPrev: "이전 일치",
  findNext: "다음 일치",
  findCount: "{current} / {total}",
  findNoMatches: "일치 항목 없음",
  htmlNotice: "스크립트와 외부 자료는 불러오지 않았어요",
  svgNotice: "외부 참조와 스크립트를 제거한 안전 이미지예요",
  markdownNotice: "원시 HTML과 외부 이미지 자동 로드를 껐어요",
  csvNotice: "수식은 실행하지 않고 문자로만 표시해요",
  structuredFallback: "표시 한도를 넘어 소스로 전환했어요",
  structuredTable: "표",
  structuredTree: "트리",
  permissionDenied: "이 파일을 볼 권한이 없어요",
  fileChanged: "파일이 바뀌었어요. 다시 열어 주세요",
  fileNotFound: "파일을 찾을 수 없어요",
  fileTooLarge: "미리보기 크기를 넘었어요",
  unsupportedFormat: "이 형식은 미리 볼 수 없어요",
  loadFailed: "파일을 불러오지 못했어요",
  loading: "불러오는 중",
  executableTitle: "실행 가능한 파일이에요",
  executableWarning: "실행하면 이 기기의 파일이 바뀔 수 있어요",
  executableNote: "자동 실행하지 않았어요. 내용을 확인하거나 내려받을지 직접 선택해 주세요.",
  mediaCodecFallback: "이 브라우저에서 재생할 수 없는 형식일 수 있어요.",
  pdfFallback: "브라우저가 PDF 미리보기를 지원하지 않으면 내려받아 확인해 주세요.",
  listView: "목록",
  gridView: "격자",
  galleryEmpty: "이 폴더에 파일이 없어요",
  galleryTruncated: "불러온 항목만 표시해요",
  metadataName: "이름",
  metadataSize: "크기",
  metadataMime: "형식",
  metadataStatus: "실행 가능 여부",
  metadataExecutableYes: "예 (실행 가능)",
  metadataExecutableNo: "아니요",
  lightboxLabel: "미디어 크게 보기",
  viewerLabel: "파일 보기",
  remoteImageBlocked: "외부 이미지는 자동으로 불러오지 않았어요",
  lineCount: "{count}줄",
  copySource: "복사",
  copied: "복사됨",
  viewerItemCounter: "{name} ({index}/{total})",
} as const;

export type FileViewerMessageKey = keyof typeof koFileViewerMessages;

const enFileViewerMessages: Record<FileViewerMessageKey, string> = {
  preview: "Preview",
  source: "Source",
  openFullScreen: "View full screen",
  download: "Download",
  share: "Share",
  close: "Close",
  back: "Back",
  reload: "Reload",
  cancel: "Cancel",
  viewSourceReadOnly: "View read-only source",
  previousFile: "Previous file",
  nextFile: "Next file",
  zoomIn: "Zoom in",
  zoomOut: "Zoom out",
  zoomReset: "Fit to screen",
  fit: "Fit",
  findPlaceholder: "Find in file",
  findPrev: "Previous match",
  findNext: "Next match",
  findCount: "{current} / {total}",
  findNoMatches: "No matches",
  htmlNotice: "Scripts and external resources were not loaded",
  svgNotice: "Safe image with external references and scripts stripped",
  markdownNotice: "Raw HTML and automatic remote images are disabled",
  csvNotice: "Formulas are shown as plain text and are not evaluated",
  structuredFallback: "Switched to source because display limits were exceeded",
  structuredTable: "Table",
  structuredTree: "Tree",
  permissionDenied: "You do not have permission to view this file",
  fileChanged: "The file changed. Please reopen it",
  fileNotFound: "File not found",
  fileTooLarge: "This file exceeds the preview size limit",
  unsupportedFormat: "This format cannot be previewed",
  loadFailed: "Could not load this file",
  loading: "Loading",
  executableTitle: "Executable file warning",
  executableWarning: "Running this file may modify files on this device",
  executableNote: "It was not executed automatically. Choose whether to inspect source or download.",
  mediaCodecFallback: "This format may not be playable in this browser.",
  pdfFallback: "If inline PDF preview is unavailable, download the file to view it.",
  listView: "List",
  gridView: "Grid",
  galleryEmpty: "No files in this folder",
  galleryTruncated: "Showing loaded items only",
  metadataName: "Name",
  metadataSize: "Size",
  metadataMime: "Type",
  metadataStatus: "Executable",
  metadataExecutableYes: "Yes (executable)",
  metadataExecutableNo: "No",
  lightboxLabel: "Media lightbox",
  viewerLabel: "File viewer",
  remoteImageBlocked: "External image was not loaded automatically",
  lineCount: "{count} lines",
  copySource: "Copy",
  copied: "Copied",
  viewerItemCounter: "{name} ({index}/{total})",
};

const FILE_VIEWER_CATALOG: Record<UiLanguage, Record<FileViewerMessageKey, string>> = {
  ko: koFileViewerMessages,
  en: enFileViewerMessages,
};

function interpolate(template: string, params?: Record<string, string | number>): string {
  if (!params) return template;
  return template.replace(/\{([a-zA-Z0-9_]+)\}/g, (match, name: string) =>
    Object.hasOwn(params, name) ? String(params[name]) : match,
  );
}

function translateViewerMessage(
  lang: UiLanguage,
  key: FileViewerMessageKey,
  params?: Record<string, string | number>,
): string {
  const catalog = FILE_VIEWER_CATALOG[lang] ?? koFileViewerMessages;
  return interpolate(catalog[key], params);
}

export function useFileViewerI18n() {
  const lang = useLocaleStore((s) => s.language);
  const t = useCallback(
    (key: FileViewerMessageKey, params?: Record<string, string | number>) =>
      translateViewerMessage(lang, key, params),
    [lang],
  );
  return { lang, t };
}
