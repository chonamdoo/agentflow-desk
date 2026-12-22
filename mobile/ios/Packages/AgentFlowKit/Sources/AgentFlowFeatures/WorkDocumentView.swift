import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
import WebKit

enum LockedPage {
    static let ruleListId = "agentflow-locked-document"
    static let rules = #"""
    [{"trigger":{"url-filter":"^https?:"},"action":{"type":"block"}},
     {"trigger":{"url-filter":"^wss?:"},"action":{"type":"block"}},
     {"trigger":{"url-filter":"^ftp:"},"action":{"type":"block"}},
     {"trigger":{"url-filter":"^file:"},"action":{"type":"block"}}]
    """#
    private static let policy =
        "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:; form-action 'none'; base-uri 'none'"

    static func html(_ document: WorkDocument) -> String {
        """
        <!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="\(policy)">\
        <meta name="viewport" content="width=device-width,initial-scale=1"><style>svg,img{max-width:100%;height:auto}</style></head>\
        <body>\(document.content)</body></html>
        """
    }

    @MainActor
    static func makeView() -> WKWebView {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.defaultWebpagePreferences.allowsContentJavaScript = false
        configuration.preferences.javaScriptCanOpenWindowsAutomatically = false
        return WKWebView(frame: .zero, configuration: configuration)
    }
}

@MainActor
final class LockedPageLoader: NSObject, WKNavigationDelegate {
    private(set) var isFinished = false
    private var startedPage = false
    private let onFailure: () -> Void

    init(onFailure: @escaping () -> Void) {
        self.onFailure = onFailure
    }

    func load(_ document: WorkDocument, in view: WKWebView) async {
        view.navigationDelegate = self
        guard let store = WKContentRuleListStore.default(),
              let rules = try? await store.compileContentRuleList(
                  forIdentifier: LockedPage.ruleListId, encodedContentRuleList: LockedPage.rules
              ) else {
            onFailure()
            return
        }
        view.configuration.userContentController.add(rules)
        view.loadHTMLString(LockedPage.html(document), baseURL: nil)
    }

    func allows(_ url: URL?) -> Bool {
        guard !startedPage, url?.scheme == "about" else { return false }
        startedPage = true
        return true
    }

    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction) async -> WKNavigationActionPolicy {
        allows(navigationAction.request.url) ? .allow : .cancel
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation?) {
        isFinished = true
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation?, withError error: any Error) {
        onFailure()
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation?, withError error: any Error) {
        if !isFinished { onFailure() }
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        onFailure()
    }
}

@MainActor
private struct LockedDocument {
    let document: WorkDocument
    let onFailure: () -> Void

    func makeCoordinator() -> LockedPageLoader { LockedPageLoader(onFailure: onFailure) }

    func makeView(_ loader: LockedPageLoader) -> WKWebView {
        let view = LockedPage.makeView()
        Task { await loader.load(document, in: view) }
        return view
    }
}

#if os(iOS)
extension LockedDocument: UIViewRepresentable {
    func makeUIView(context: Context) -> WKWebView { makeView(context.coordinator) }
    func updateUIView(_ view: WKWebView, context: Context) {}
}
#else
extension LockedDocument: NSViewRepresentable {
    func makeNSView(context: Context) -> WKWebView { makeView(context.coordinator) }
    func updateNSView(_ view: WKWebView, context: Context) {}
}
#endif

struct WorkDocumentView: View {
    private static let previewHeight: CGFloat = 240

    @Environment(\.colorScheme) private var colorScheme
    let document: WorkDocument
    let title: String
    @State private var isBroken = false
    @State private var showsSource = false
    @State private var isExpanded = false

    var body: some View {
        if document.format == .markdown {
            MarkdownText(document.content)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier("work-document")
        } else {
            page.id(document)
        }
    }

    private var page: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            if isBroken {
                Text("그리지 못해서 원문을 보여 줘요.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
            }
            if showsSource || isBroken {
                Text(document.content)
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("work-document-source")
            } else {
                LockedDocument(document: document) { isBroken = true }
                    .frame(maxWidth: .infinity)
                    .frame(height: Self.previewHeight)
                    .clipShape(shape)
                    .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("\(title) 미리보기")
                    .accessibilityIdentifier("work-document")
            }
            if !isBroken {
                HStack(spacing: AgentFlowSpace.u4) {
                    if !showsSource {
                        Button("크게 보기") { isExpanded = true }
                            .frame(minHeight: AgentFlowLayout.controlMinHeight)
                            .accessibilityIdentifier("work-document-full")
                    }
                    Button(showsSource ? "그림으로 보기" : "원문 보기") { showsSource.toggle() }
                        .frame(minHeight: AgentFlowLayout.controlMinHeight)
                        .accessibilityIdentifier("work-document-raw")
                }
                .font(AgentFlowFont.ui.weight(.medium))
                .foregroundStyle(palette.accent)
                .buttonStyle(.plain)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .sheet(isPresented: $isExpanded) {
            NavigationStack {
                LockedDocument(document: document) {
                    isBroken = true
                    isExpanded = false
                }
                .navigationTitle(title)
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) { Button("닫기") { isExpanded = false } }
                }
            }
        }
    }
}
