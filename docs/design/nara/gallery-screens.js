(() => {
  const params = new URLSearchParams(window.naraParams || "");
  const gallery = params.get("gallery");
  if (!gallery || params.get("phone") || params.get("web")) return;

  const OLD_TOPIC = "대화 검색 속도 개선";
  const EMPTY_TOPIC = "새 대화";
  const THREAD_ACTIONS_FRACTION = 0.45;
  const DECISION_FRACTION_TALL = 0.66;
  const DECISION_FRACTION_COMPACT = 0.60;

  const el = (tag, className, text) => {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  };

  const iconMarkup = (name, size = 16) =>
    typeof NaraIcons !== "undefined" && typeof NaraIcons.icon === "function"
      ? NaraIcons.icon(name, size)
      : "";

  const makeMetaRow = (label, value) => {
    const row = el("div", "naraGalleryMetaRow");
    row.append(
      el("span", "naraGalleryMetaKey", label),
      el("span", "naraGalleryMetaVal", value),
    );
    return row;
  };

  const makeBadge = (text, tone) => {
    const badge = el("span", "naraGalleryBadge", text);
    if (tone) badge.dataset.tone = tone;
    return badge;
  };

  const setNativeTextareaValue = (textarea, value) => {
    const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, "value").set;
    setter.call(textarea, value);
    textarea.dispatchEvent(new Event("input", { bubbles: true }));
    textarea.dispatchEvent(new Event("change", { bubbles: true }));
  };

  const getCurrentTitle = () => {
    const node = document.querySelector(".titlebar b.cut");
    return node ? node.textContent.trim() : "";
  };

  const renameTopicInChrome = (newTopic, renamedNodes) => {
    for (const root of document.querySelectorAll(".titlebar, .sidebar")) {
      const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      let node = walker.nextNode();
      while (node) {
        if (node.nodeValue && node.nodeValue.includes(OLD_TOPIC)) {
          const orig = node.nodeValue;
          const next = orig.replaceAll(OLD_TOPIC, newTopic);
          node.nodeValue = next;
          renamedNodes.push({ node, orig, next });
        }
        node = walker.nextNode();
      }
    }
  };

  const restoreRenamedNodes = (renamedNodes) => {
    while (renamedNodes.length) {
      const { node, orig, next } = renamedNodes.pop();
      if (node.isConnected && node.nodeValue === next) node.nodeValue = orig;
    }
  };

  const collapseRightPanelIfOpen = (selector, textNeedle) => {
    const rightPanel = [...document.querySelectorAll(selector)].find(node => {
      if (textNeedle && !(node.textContent || "").includes(textNeedle)) return false;
      return node.getBoundingClientRect().width > 120;
    });
    if (!rightPanel) return false;
    const threadBtn = [...document.querySelectorAll(".titlebar button")].find(btn =>
      (btn.textContent || "").trim().includes("스레드"),
    );
    if (!threadBtn) return false;
    threadBtn.click();
    return true;
  };

  const applyChatContext = ({ topic, pairs, compactLog, renamedNodes }) => {
    const article = document.querySelector(".historyLog article");
    if (!article) return false;
    const firstSpeaker = article.querySelector(".turnPair .response .speaker");
    const speakerTemplate = firstSpeaker ? firstSpeaker.cloneNode(true) : null;
    const nodes = pairs.map((pairData, idx) => {
      const pair = el("div", "turnPair");
      pair.dataset.exchange = String(idx);
      const mine = el("div", "mine", pairData.q);
      const response = el("div", "response");
      if (speakerTemplate) response.append(speakerTemplate.cloneNode(true));
      response.append(el("p", "naraGalleryTurnBody", pairData.a));
      pair.append(mine, response);
      return pair;
    });
    article.replaceChildren(...nodes);
    article.dataset.naraGalleryTopic = topic;
    renameTopicInChrome(topic, renamedNodes);
    const historyLog = document.querySelector(".historyLog");
    if (historyLog) {
      const chatPane = historyLog.closest(".chat") || document.body;
      chatPane.classList.add("naraGalleryChat");
      if (compactLog) historyLog.classList.add("naraGalleryDecisionLog");
      historyLog.scrollTop = historyLog.scrollHeight;
    }
    return true;
  };

  const clearChatClasses = () => {
    document.querySelectorAll(".naraGalleryChat").forEach(node => node.classList.remove("naraGalleryChat"));
    document.querySelectorAll(".naraGalleryDecisionLog").forEach(node => node.classList.remove("naraGalleryDecisionLog"));
  };

  const syncComposerWidth = (dockEl, getFraction) => {
    if (!dockEl || !dockEl.parentElement) return;
    const composer = dockEl.parentElement.querySelector(':scope > .compose > [data-part="input"]');
    if (composer) {
      dockEl.style.setProperty("--nara-composer-w", `${composer.getBoundingClientRect().width}px`);
    } else {
      dockEl.style.removeProperty("--nara-composer-w");
    }
    dockEl.style.setProperty("--thread-actions-fraction", String(getFraction()));
  };

  const createDockFrame = ({ className, testId, ariaLabel, heading, controlBtn, getFraction }) => {
    const dock = el("section", `naraApprovalsDock ${className}`);
    dock.dataset.testid = testId;
    dock.setAttribute("aria-label", ariaLabel);
    dock.style.setProperty("--thread-actions-fraction", String(getFraction()));

    const top = el("div", "naraApprovalsTop");
    const head = el("div", "naraApprovalsHead");
    const controls = el("div", "naraApprovalsHeadControls");
    const badgeEl = el("small");
    controls.append(badgeEl);
    if (controlBtn) controls.append(controlBtn);
    head.append(el("h3", "", heading), controls);

    const statusEl = el("small", "naraApprovalsStatus");
    top.append(head, statusEl);

    const scrollEl = el("div", "naraApprovalsScroll");
    const actionsEl = el("div", "proofActions");
    dock.append(top, scrollEl, actionsEl);
    return { dock, badgeEl, statusEl, scrollEl, actionsEl };
  };

  const mountDockInChat = (dockEl, getFraction) => {
    const compose = document.querySelector(".chat > .compose");
    if (!compose || !compose.parentElement) return null;
    const pane = compose.parentElement;
    if (dockEl.parentElement !== pane || dockEl.nextElementSibling !== compose) {
      pane.insertBefore(dockEl, compose);
    }
    syncComposerWidth(dockEl, getFraction);
    const historyLog = document.querySelector(".historyLog");
    if (historyLog) historyLog.scrollTop = historyLog.scrollHeight;
    let resizeObserver = null;
    if (typeof ResizeObserver !== "undefined") {
      resizeObserver = new ResizeObserver(() => syncComposerWidth(dockEl, getFraction));
      resizeObserver.observe(pane);
      const inputEl = pane.querySelector(':scope > .compose > [data-part="input"]');
      if (inputEl) resizeObserver.observe(inputEl);
    }
    const onResize = () => syncComposerWidth(dockEl, getFraction);
    window.addEventListener("resize", onResize);
    return () => {
      if (resizeObserver) resizeObserver.disconnect();
      window.removeEventListener("resize", onResize);
    };
  };

  const makeButton = (label, className, testId, onClick) => {
    const btn = el("button", className, label);
    btn.type = "button";
    btn.dataset.testid = testId;
    btn.addEventListener("click", onClick);
    return btn;
  };

  const focusTestId = (root, testId, fallbackTestId) => {
    if (!root) return;
    const first = testId ? root.querySelector(`[data-testid="${testId}"]`) : null;
    if (first && !first.disabled) {
      first.focus({ preventScroll: true });
      return;
    }
    const fallback = fallbackTestId ? root.querySelector(`[data-testid="${fallbackTestId}"]`) : null;
    if (fallback && !fallback.disabled) fallback.focus({ preventScroll: true });
  };

  const trapDialogTab = (dialog) => {
    dialog.addEventListener("keydown", (event) => {
      if (event.key !== "Tab") return;
      const items = [...dialog.querySelectorAll("button:not(:disabled),[href],input:not(:disabled),textarea:not(:disabled),[tabindex]:not([tabindex='-1'])")]
        .filter(node => node.offsetParent !== null);
      if (!items.length) return;
      const first = items[0];
      const last = items[items.length - 1];
      if (event.shiftKey && (document.activeElement === first || document.activeElement === dialog)) {
        event.preventDefault();
        last.focus({ preventScroll: true });
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus({ preventScroll: true });
      }
    });
  };

  const observeConversation = ({ initialKey, renamedTopic, isReady, isStale, onMount, onUnmount }) => {
    let mounted = false;
    let updating = false;
    let observer = null;
    let scheduled = false;

    const schedule = () => {
      if (scheduled) return;
      scheduled = true;
      requestAnimationFrame(() => requestAnimationFrame(() => {
        scheduled = false;
        sync();
      }));
    };

    const sync = () => {
      if (updating) return;
      updating = true;
      try {
        const title = getCurrentTitle();
        const matches = title === initialKey || (Boolean(renamedTopic) && title === renamedTopic);
        if (!matches || !isReady()) {
          if (mounted) {
            onUnmount();
            mounted = false;
          }
          return;
        }
        if (!mounted || (isStale && isStale())) {
          const ok = onMount(schedule);
          if (ok) mounted = true;
        }
      } finally {
        updating = false;
      }
    };

    const start = () => {
      sync();
      observer = new MutationObserver(sync);
      observer.observe(document.getElementById("root") || document.body, { childList: true, subtree: true });
    };

    if (document.readyState === "loading") {
      document.addEventListener("DOMContentLoaded", start, { once: true });
    } else {
      start();
    }
  };

  const initSwarm = () => {
    const TOPIC = "갤러리 검사 정리";
    const BATCH_ID = "batch-demo";
    const SLICES = [
      {
        title: "등록되지 않은 화면 찾기",
        owner: "claude · high",
        status: "대기",
        ownedPaths: "experiments/desk-gpui/crates/desk-gpui/src/gallery/",
        command: "tools/gallery-gate.sh",
      },
      {
        title: "시안 링크 확인",
        owner: "codex · medium",
        status: "대기",
        ownedPaths: "docs/design/nara/check-feature-links.mjs",
        command: "node docs/design/nara/check-feature-links.mjs focused menus",
      },
    ];
    let batchState = "proposed";
    let statusMessage = "";
    let collapsedTried = false;
    let cleanupDock = null;
    let dockRef = null;
    const renamedNodes = [];

    const buildDock = () => {
      const refreshBtn = makeButton("새로고침", "naraApprovalsToggle", "swarm-batch-refresh", () => {
        batchState = "proposed";
        statusMessage = "";
        renderState("swarm-batch-refresh");
      });
      const { dock, badgeEl, statusEl, scrollEl, actionsEl } = createDockFrame({
        className: "naraGallerySwarm",
        testId: "swarm-batches-panel",
        ariaLabel: "병렬 작업 묶음",
        heading: "병렬 작업 묶음",
        controlBtn: refreshBtn,
        getFraction: () => THREAD_ACTIONS_FRACTION,
      });
      statusEl.classList.add("naraGalleryMono");

      const list = el("div", "naraApprovalsList");
      list.dataset.testid = `swarm-batch-card-${BATCH_ID}`;
      SLICES.forEach((slice, idx) => {
        const card = el("article", "naraApprovalCard");
        card.dataset.testid = `swarm-slice-row-${BATCH_ID}-${idx}`;
        const head = el("div", "between");
        head.append(
          el("strong", "naraApprovalTitle", `○ ${slice.title}`),
          el("span", "naraApprovalMeta", `담당 ${slice.owner} · ${slice.status}`),
        );
        const details = el("div", "naraApprovalReason");
        details.append(makeMetaRow("범위", slice.ownedPaths), makeMetaRow("명령", slice.command));
        card.append(head, details);
        list.append(card);
      });
      scrollEl.append(list);

      const renderState = (restoreTestId) => {
        if (batchState === "proposed") {
          badgeEl.textContent = "● 승인 대기 · 통합 대기";
          statusEl.textContent = statusMessage || `묶음 ID: ${BATCH_ID} · 2개 일`;
        } else if (batchState === "approved") {
          badgeEl.textContent = "● 실행 대기 · 통합 대기";
          statusEl.textContent = `승인됨 · ${BATCH_ID} 실행을 준비합니다.`;
        } else {
          badgeEl.textContent = "○ 거절됨";
          statusEl.textContent = `거절됨 · ${BATCH_ID} 계획을 실행하지 않았습니다.`;
        }
        const disabled = batchState !== "proposed";
        const approveBtn = makeButton("승인하고 실행", "b p sm", "swarm-batch-approve", () => {
          batchState = "approved";
          statusMessage = "";
          renderState("swarm-batch-refresh");
        });
        const rejectBtn = makeButton("거절", "b sm", "swarm-batch-reject", () => {
          batchState = "rejected";
          statusMessage = "";
          renderState("swarm-batch-refresh");
        });
        const reviseBtn = makeButton("계획 수정", "b sm", "swarm-batch-revise", () => {
          statusMessage = `묶음 ID: ${BATCH_ID} · 계획 수정 화면은 이 시안에서 예시로만 표시해요.`;
          renderState("swarm-batch-revise");
        });
        approveBtn.disabled = disabled;
        rejectBtn.disabled = disabled;
        reviseBtn.disabled = disabled;
        actionsEl.replaceChildren(approveBtn, rejectBtn, reviseBtn);
        if (restoreTestId) focusTestId(dock, restoreTestId, "swarm-batch-refresh");
      };

      renderState();
      return dock;
    };

    observeConversation({
      initialKey: OLD_TOPIC,
      renamedTopic: TOPIC,
      isReady: () => Boolean(document.querySelector(".chat > .compose") && document.querySelector(".historyLog article")),
      isStale: () => {
        const article = document.querySelector(".historyLog article");
        return !dockRef || !dockRef.isConnected || article?.dataset.naraGalleryTopic !== TOPIC;
      },
      onMount: (schedule) => {
        if (!collapsedTried) {
          collapsedTried = true;
          if (collapseRightPanelIfOpen("aside, .dock, .inspector, section", "호환성 검사")) {
            schedule();
            return false;
          }
        }
        applyChatContext({
          topic: TOPIC,
          pairs: [{
            q: "등록되지 않은 화면이랑 깨진 시안 링크를 같이 확인해 줄래?",
            a: "범위가 겹치지 않는 두 일로 나눠 준비했어요. 아래 내용을 확인하고 승인해 주세요.",
          }],
          compactLog: false,
          renamedNodes,
        });
        if (!dockRef) dockRef = buildDock();
        if (cleanupDock) cleanupDock();
        cleanupDock = mountDockInChat(dockRef, () => THREAD_ACTIONS_FRACTION);
        return Boolean(cleanupDock);
      },
      onUnmount: () => {
        if (cleanupDock) {
          cleanupDock();
          cleanupDock = null;
        }
        if (dockRef) dockRef.remove();
        clearChatClasses();
        restoreRenamedNodes(renamedNodes);
        collapsedTried = false;
      },
    });
  };

  const initDraft = () => {
    const EXISTING_DRAFT = "월말 정산 배치가 두 번 연속 지연됐어요. 재시도 정책을 정리해 주세요.";
    const STARTER_TITLE = "글 다듬기";
    const STARTER_PROMPT = "아래 글을 더 읽기 쉽게 다듬어 주세요.";
    const ATTACHMENTS = ["정산_로그.csv", "실패_요약.md"];

    let attRow = null;
    let dialogEl = null;
    let draftSeeded = false;
    let draftResolved = false;
    let closingForUnmount = false;
    let collapsedTried = false;

    const removeAttachments = () => {
      if (attRow) {
        attRow.remove();
        attRow = null;
      }
    };

    const ensureAttachments = (inputFrame, textarea) => {
      if (attRow && attRow.parentElement === inputFrame) return;
      removeAttachments();
      const { icon } = NaraIcons;
      attRow = el("div", "naraGalleryAtts");
      attRow.setAttribute("aria-label", "첨부 파일 목록");
      for (const name of ATTACHMENTS) {
        const chip = el("span", "naraGalleryAtt");
        chip.dataset.testid = "composer-attachment-chip";
        chip.innerHTML = icon("card", 14);
        chip.append(el("span", "", name));
        attRow.append(chip);
      }
      inputFrame.insertBefore(attRow, textarea);
    };

    const closeDialogWith = (action) => {
      const liveTextarea = document.querySelector('.compose > [data-part="input"] textarea[aria-label="메시지"]');
      if (liveTextarea) {
        if (action === "append") {
          const current = liveTextarea.value;
          setNativeTextareaValue(liveTextarea, current ? `${current}\n\n${STARTER_PROMPT}` : STARTER_PROMPT);
        } else if (action === "replace") {
          setNativeTextareaValue(liveTextarea, STARTER_PROMPT);
        }
      }
      draftResolved = true;
      if (dialogEl && dialogEl.open) dialogEl.close();
    };

    const openDialog = (liveTextarea) => {
      const { button, note } = NaraParts;
      if (!dialogEl) {
        dialogEl = el("dialog", "dialog naraGalleryDraftDialog");
        dialogEl.tabIndex = -1;
        dialogEl.setAttribute("role", "alertdialog");
        dialogEl.setAttribute("aria-labelledby", "nara-draft-title");
        dialogEl.setAttribute("aria-describedby", "nara-draft-desc");
        dialogEl.dataset.testid = "starter-overwrite-dialog";

        dialogEl.addEventListener("cancel", (event) => {
          event.preventDefault();
          closeDialogWith("cancel");
        });
        dialogEl.addEventListener("close", () => {
          if (closingForUnmount) return;
          const ta = document.querySelector('.compose > [data-part="input"] textarea[aria-label="메시지"]');
          if (ta) ta.focus({ preventScroll: true });
        });
        dialogEl.addEventListener("click", (event) => {
          if (event.target === dialogEl) {
            closeDialogWith("cancel");
            return;
          }
          const btn = event.target.closest("[data-draft-action]");
          if (btn) closeDialogWith(btn.dataset.draftAction);
        });
        trapDialogTab(dialogEl);
        document.body.append(dialogEl);
      }

      const inner = el("div", "naraGalleryDraftInner");
      const title = el("b", "", "작성 중인 초안이 있어요");
      title.id = "nara-draft-title";
      const desc = el("p", "", `‘${STARTER_TITLE}’ 예시를 초안에 어떻게 넣을까요? 바로 전송되지는 않아요.`);
      desc.id = "nara-draft-desc";

      const preview = el("div", "naraGalleryPreview");
      const previewBody = el("p", "naraGalleryPreviewBody", liveTextarea.value);
      previewBody.dataset.testid = "starter-overwrite-preview";
      preview.append(el("span", "naraGalleryPreviewLabel", "현재 작성 중인 초안"), previewBody);

      const infoWrap = el("div");
      infoWrap.innerHTML = note({ title: `어떤 버튼을 눌러도 첨부 파일 ${ATTACHMENTS.length}개는 그대로 남아요.`, sub: "", kind: "info" });

      const actions = el("div", "naraGalleryActions");
      actions.innerHTML = [
        button({ label: "취소", kind: "text", size: "page", data: { "data-draft-action": "cancel", "data-testid": "starter-overwrite-keep" } }),
        button({ label: "바꾸기", kind: "tonal", size: "page", data: { "data-draft-action": "replace", "data-testid": "starter-overwrite-replace" } }),
        button({ label: "이어 붙이기", kind: "primary", size: "page", data: { "data-draft-action": "append", "data-testid": "starter-overwrite-append" } }),
      ].join("");

      inner.append(title, desc, preview, infoWrap.firstElementChild, actions);
      dialogEl.replaceChildren(inner);
      if (!dialogEl.open) dialogEl.showModal();
      const firstBtn = dialogEl.querySelector("[data-draft-action='cancel']");
      if (firstBtn) firstBtn.focus({ preventScroll: true });
    };

    observeConversation({
      initialKey: EMPTY_TOPIC,
      isReady: () => Boolean(
        typeof NaraIcons !== "undefined" &&
        typeof NaraParts !== "undefined" &&
        document.querySelector('.compose > [data-part="input"] textarea[aria-label="메시지"]'),
      ),
      isStale: () => !attRow || !attRow.isConnected,
      onMount: (schedule) => {
        const inputFrame = document.querySelector('.compose > [data-part="input"]');
        const textarea = inputFrame?.querySelector('textarea[aria-label="메시지"]');
        if (!inputFrame || !textarea) return false;
        if (!collapsedTried && window.innerWidth <= 679) {
          collapsedTried = true;
          if (collapseRightPanelIfOpen(".threadpop", "")) {
            schedule();
            return false;
          }
        }
        if (!draftSeeded) {
          draftSeeded = true;
          setNativeTextareaValue(textarea, EXISTING_DRAFT);
        }
        ensureAttachments(inputFrame, textarea);
        if (!draftResolved) openDialog(textarea);
        return true;
      },
      onUnmount: () => {
        removeAttachments();
        if (dialogEl && dialogEl.open) {
          closingForUnmount = true;
          dialogEl.close();
          closingForUnmount = false;
        }
        collapsedTried = false;
      },
    });
  };

  const initFirstRun = () => {
    const TOPIC = "인증 흐름 정리";
    const PAIRS_FULL = [
      {
        q: "코어 저장소 인증 흐름을 정리해 줘.",
        a: "현재 변경 파일을 확인한 뒤 정리 초안을 만들게요. 토큰 발급·갱신·폐기 경로를 표로 묶어 드리겠습니다.",
      },
      {
        q: "만료 시 재시도 횟수 제한도 같이 적어 줘.",
        a: "네, 재시도 상한과 실패 시 로그아웃 처리 순서를 함께 정리할게요. 작업 도구가 준비되면 바로 자동 검증까지 이어서 실행할 수 있어요.",
      },
    ];
    const state = {
      items: [
        {
          id: "tools",
          tone: "failed",
          iconName: "warn",
          title: "af 도구 설정을 마치지 못했어요",
          sub: "tools resolve 실패: af binary not found",
          action: "dismiss",
          cmd: "",
          cmdActions: [],
        },
        {
          id: "path",
          tone: "",
          iconName: "info",
          title: "터미널에서 af 쓰기",
          sub: "셸 설정 파일은 고치지 않아요. 아래 한 줄을 터미널에 넣어 PATH에 추가하세요.",
          action: "",
          cmd: 'export PATH="$HOME/.agent-flow/bin:$PATH"',
          cmdActions: ["copy", "dismiss"],
        },
        {
          id: "scope",
          tone: "",
          iconName: "info",
          title: "af scope init 한 번 실행하기",
          sub: "아직 범위 설정이 없어요. 앱이 대신 실행하지 않으니 터미널에서 실행한 뒤 다시 확인해 주세요.",
          action: "",
          cmd: "af scope init",
          cmdActions: ["copy", "recheck"],
        },
      ],
      copied: {},
    };
    let bannerSlot = null;
    let dialogEl = null;
    let collapsedTried = false;
    let closingForUnmount = false;
    let detailsAutoOpened = false;
    let openHandlerBound = false;
    const renamedNodes = [];

    const renderBanner = () => {
      const historyLog = document.querySelector(".historyLog");
      if (!historyLog || !historyLog.parentElement) return;
      if (!state.items.length) {
        if (bannerSlot) {
          bannerSlot.remove();
          bannerSlot = null;
        }
        return;
      }
      if (!bannerSlot) {
        bannerSlot = el("div", "naraGalleryBanner");
        bannerSlot.dataset.testid = "first-run-af-banner";
      }
      if (bannerSlot.parentElement !== historyLog.parentElement || bannerSlot.nextElementSibling !== historyLog) {
        historyLog.parentElement.insertBefore(bannerSlot, historyLog);
      }
      bannerSlot.innerHTML = NaraParts.note({
        title: "작업 도구 설정이 필요해요",
        sub: `확인할 항목 ${state.items.length}개`,
        kind: "",
        action: NaraParts.button({
          label: "확인",
          size: "line",
          kind: "tonal",
          data: { "data-open-details": "true" },
        }),
      });
    };

    const copyLabel = (id) => {
      if (state.copied[id] === "ok") return "복사됨";
      if (state.copied[id] === "fail") return "복사 실패";
      return "복사";
    };

    const renderDialogContent = (restoreSel) => {
      if (!dialogEl) return;
      const { button, list, item, command } = NaraParts;
      const rows = state.items.map(it => {
        const lead = `<i class="ld${it.tone === "failed" ? " bad" : ""}">${iconMarkup(it.iconName, 20)}</i>`;
        const rightAction = it.action === "dismiss"
          ? button({ label: "닫기", size: "line", kind: "tonal", data: { "data-dismiss": it.id } })
          : "";
        const cmdBtns = it.cmdActions.map(act => {
          if (act === "copy") {
            return button({ label: copyLabel(it.id), size: "line", kind: "tonal", data: { "data-copy": it.id } });
          }
          if (act === "dismiss") {
            return button({ label: "닫기", size: "line", kind: "tonal", data: { "data-dismiss": it.id } });
          }
          return button({ label: "다시 확인", size: "line", kind: "tonal", data: { "data-recheck": it.id } });
        });
        return item({
          lead,
          title: it.title,
          sub: it.sub,
          tone: it.tone || undefined,
          action: rightAction,
          more: it.cmd ? command(it.cmd, cmdBtns) : "",
        });
      });

      const inside = el("div", "inside");
      const head = el("div", "modalhead");
      head.append(el("h2", "grow", "작업 도구 설정이 필요해요"));
      const closeBtn = el("button", "icon");
      closeBtn.type = "button";
      closeBtn.setAttribute("aria-label", "닫기");
      closeBtn.dataset.closeDetails = "true";
      closeBtn.innerHTML = iconMarkup("x", 18);
      head.append(closeBtn);

      const body = el("div", "naraGalleryFirstRunBody");
      body.innerHTML = list(rows);
      inside.append(head, body);
      dialogEl.replaceChildren(inside);

      if (restoreSel) {
        const target = dialogEl.querySelector(restoreSel)
          || dialogEl.querySelector("[data-dismiss],[data-copy],[data-recheck],[data-close-details]");
        if (target) target.focus({ preventScroll: true });
      }
    };

    const handleCopy = async (copyId) => {
      const found = state.items.find(it => it.id === copyId);
      if (!found) return;
      try {
        if (!navigator.clipboard || typeof navigator.clipboard.writeText !== "function") {
          throw new Error("clipboard unavailable");
        }
        await navigator.clipboard.writeText(found.cmd);
        state.copied[copyId] = "ok";
      } catch {
        state.copied[copyId] = "fail";
      }
      renderDialogContent(`[data-copy="${copyId}"]`);
    };

    const ensureDialog = () => {
      if (dialogEl) return dialogEl;
      dialogEl = el("dialog", "dialog naraGalleryFirstRunDialog");
      dialogEl.tabIndex = -1;
      dialogEl.dataset.testid = "first-run-af-dialog";
      dialogEl.setAttribute("aria-label", "작업 도구 설정이 필요해요");
      dialogEl.addEventListener("close", () => {
        if (closingForUnmount) return;
        const opener = document.querySelector("[data-open-details]");
        if (opener) {
          opener.focus({ preventScroll: true });
          return;
        }
        const textarea = document.querySelector('.compose > [data-part="input"] textarea[aria-label="메시지"]');
        if (textarea) textarea.focus({ preventScroll: true });
      });
      dialogEl.addEventListener("click", (event) => {
        if (event.target === dialogEl) {
          dialogEl.close();
          return;
        }
        const target = event.target.closest("[data-close-details],[data-dismiss],[data-copy],[data-recheck]");
        if (!target) return;
        if (target.hasAttribute("data-close-details")) {
          dialogEl.close();
          return;
        }
        const dismissId = target.getAttribute("data-dismiss");
        if (dismissId) {
          state.items = state.items.filter(it => it.id !== dismissId);
          renderBanner();
          if (!state.items.length) dialogEl.close();
          else renderDialogContent("[data-dismiss],[data-copy],[data-recheck]");
          return;
        }
        const copyId = target.getAttribute("data-copy");
        if (copyId) {
          handleCopy(copyId);
          return;
        }
        const recheckId = target.getAttribute("data-recheck");
        if (recheckId) {
          state.items = state.items.filter(it => it.id !== recheckId);
          renderBanner();
          if (!state.items.length) dialogEl.close();
          else renderDialogContent("[data-dismiss],[data-copy],[data-recheck]");
        }
      });
      trapDialogTab(dialogEl);
      document.body.append(dialogEl);
      return dialogEl;
    };

    const openDialog = () => {
      if (!state.items.length) return;
      const d = ensureDialog();
      renderDialogContent("[data-dismiss],[data-copy],[data-recheck],[data-close-details]");
      if (!d.open) d.showModal();
    };

    observeConversation({
      initialKey: OLD_TOPIC,
      renamedTopic: TOPIC,
      isReady: () => Boolean(
        typeof NaraParts !== "undefined" &&
        typeof NaraIcons !== "undefined" &&
        document.querySelector(".historyLog article"),
      ),
      isStale: () => {
        const article = document.querySelector(".historyLog article");
        return article?.dataset.naraGalleryTopic !== TOPIC || (state.items.length > 0 && (!bannerSlot || !bannerSlot.isConnected));
      },
      onMount: (schedule) => {
        if (!collapsedTried) {
          collapsedTried = true;
          if (collapseRightPanelIfOpen("aside, .dock, .inspector, section", "호환성 검사")) {
            schedule();
            return false;
          }
        }
        applyChatContext({
          topic: TOPIC,
          pairs: window.innerHeight <= 420 ? PAIRS_FULL.slice(0, 1) : PAIRS_FULL,
          compactLog: false,
          renamedNodes,
        });
        renderBanner();
        if (!openHandlerBound) {
          openHandlerBound = true;
          document.addEventListener("click", (event) => {
            if (event.target.closest("[data-open-details]")) openDialog();
          });
        }
        if (!detailsAutoOpened && params.get("details") === "1") {
          detailsAutoOpened = true;
          openDialog();
        }
        return true;
      },
      onUnmount: () => {
        if (bannerSlot) {
          bannerSlot.remove();
          bannerSlot = null;
        }
        if (dialogEl && dialogEl.open) {
          closingForUnmount = true;
          dialogEl.close();
          closingForUnmount = false;
        }
        clearChatClasses();
        restoreRenamedNodes(renamedNodes);
        collapsedTried = false;
      },
    });
  };

  const initDecision = () => {
    const TOPIC = "파일 보관 방식 결정";
    const OPTIONS = [
      {
        id: "auto-clean",
        title: "자동 정리",
        recommended: true,
        splitPick: false,
        summary: "30일이 지난 임시 사본을 지우고 최종본만 남깁니다.",
        rows: [
          ["영향", "저장 공간이 줄지만 예전 임시 사본은 복구할 수 없음"],
          ["장점", "디스크 사용량이 일정하게 유지됨"],
          ["단점", "정리 전 내려받은 적 없는 파일은 사라짐"],
          ["근거", "예시 정책 메모 · 업로드 후 30일 보관 항목"],
        ],
      },
      {
        id: "keep-original",
        title: "원본 유지",
        recommended: false,
        splitPick: true,
        summary: "임시 사본까지 그대로 두고 사람이 직접 지웁니다.",
        rows: [
          ["영향", "모든 업로드 파일이 계속 남아 용량이 늘어남"],
          ["장점", "실수로 필요한 파일을 잃지 않음"],
          ["단점", "주기적으로 수동 정리가 필요함"],
          ["근거", "예시 운영 메모 · 과거 복구 요청 사례"],
        ],
      },
    ];
    const UNVERIFIED_TEXT = "[미확인] 30일 뒤 복구 요청이 얼마나 생기는지 확인된 수치가 없습니다.";
    const getFraction = () => (window.innerHeight <= 440 ? DECISION_FRACTION_COMPACT : DECISION_FRACTION_TALL);

    let cardState = "pending";
    let selectedId = OPTIONS[0].id;
    let triState = "split";
    let noticeText = "";
    let collapsedTried = false;
    let cleanupDock = null;
    let dockRef = null;
    const renamedNodes = [];

    const copyPromptToComposer = () => {
      const input = document.querySelector('.chat > .compose textarea, .chat > .compose [contenteditable="true"]');
      const draft = `${TOPIC} 제안을 최신 기준으로 다시 올려 주세요.`;
      if (!input) return false;
      if (input.tagName === "TEXTAREA") {
        setNativeTextareaValue(input, draft);
      } else {
        input.textContent = draft;
        input.dispatchEvent(new Event("input", { bubbles: true }));
      }
      return true;
    };

    const buildDock = () => {
      const toggleBtn = el("button", "naraApprovalsToggle");
      toggleBtn.type = "button";
      toggleBtn.addEventListener("click", () => {
        if (cardState === "pending") triState = triState === "split" ? "agree" : "split";
        else cardState = "pending";
        noticeText = "";
        renderState(cardState === "pending" ? "decision-triangulate-btn" : "decision-rerequest-btn");
      });

      const { dock, badgeEl, statusEl, scrollEl, actionsEl } = createDockFrame({
        className: "naraGalleryDecision",
        testId: "decision-room-panel",
        ariaLabel: "결정 제안",
        heading: "보관 방식 선택",
        controlBtn: toggleBtn,
        getFraction,
      });

      const renderState = (restoreTestId) => {
        const selected = OPTIONS.find(opt => opt.id === selectedId) || OPTIONS[0];
        const agree = triState === "agree";

        if (cardState === "pending") {
          badgeEl.textContent = "● 선택 대기";
          statusEl.textContent = noticeText || "에이전트 제시 근거(예시) · 호스트는 형식만 확인";
          toggleBtn.textContent = agree ? "다시 비교" : "다른 모델로 확인";
          toggleBtn.dataset.testid = "decision-triangulate-btn";
        } else if (cardState === "committed") {
          badgeEl.textContent = "● 실행됨";
          statusEl.textContent = noticeText || `‘${selected.title}’으로 정했어요.`;
          toggleBtn.textContent = "다시 요청하기";
          toggleBtn.dataset.testid = "decision-rerequest-btn";
        } else {
          badgeEl.textContent = "○ 취소됨";
          statusEl.textContent = noticeText || "이 제안은 닫혔어요.";
          toggleBtn.textContent = "다시 요청하기";
          toggleBtn.dataset.testid = "decision-rerequest-btn";
        }

        if (cardState !== "pending") {
          const settled = el("div", "note0");
          settled.dataset.settled = "true";
          const lead = el("i", `ld${cardState === "committed" ? " ok" : ""}`);
          lead.innerHTML = iconMarkup(cardState === "committed" ? "ok" : "x", 16);
          const wrap = el("div");
          wrap.append(
            el("b", "", cardState === "committed" ? `실행됨 · ${selected.title}` : "취소됨 · 선택하지 않고 닫음"),
            el("p", "", cardState === "committed" ? selected.summary : "필요하면 새 제안 카드를 다시 요청할 수 있어요."),
          );
          settled.append(lead, wrap);
          scrollEl.replaceChildren(settled);

          const reopenBtn = makeButton("다시 요청하기", "b p sm", "decision-reopen-btn", () => {
            cardState = "pending";
            noticeText = "";
            renderState("decision-approve-btn");
          });
          const copyBtn = makeButton("재요청 문구 복사", "b sm", "decision-copy-prompt", () => {
            const copied = copyPromptToComposer();
            noticeText = copied
              ? "재요청 문구를 입력창에 넣었어요."
              : "재요청 문구: 파일 보관 방식 결정 제안을 다시 올려 주세요.";
            renderState("decision-copy-prompt");
          });
          actionsEl.replaceChildren(reopenBtn, copyBtn);
          if (restoreTestId) focusTestId(dock, restoreTestId, "decision-reopen-btn");
          return;
        }

        const list = el("div", "naraApprovalsList");
        const note = el("div", "note0");
        note.dataset.testid = "decision-triangulation-note";
        note.dataset.tone = agree ? "ok" : "warn";
        const noteIcon = el("i", `ld${agree ? " ok" : ""}`);
        noteIcon.innerHTML = iconMarkup(agree ? "ok" : "warn", 16);
        const noteBody = el("div");
        noteBody.append(
          el("b", "", agree ? "교차 확인 · 같은 선택" : "제안과 교차 확인이 달라요"),
          el("p", "", agree ? "제안자와 재질의 확인 모두 ‘자동 정리’를 골랐어요." : "제안자: 자동 정리 · 재질의 확인: 원본 유지"),
        );
        note.append(noteIcon, noteBody);
        list.append(note);

        const group = el("div", "naraGalleryDecisionGroup");
        group.setAttribute("role", "radiogroup");
        group.setAttribute("aria-label", "보관 방식 선택지");
        group.addEventListener("keydown", (event) => {
          const idx = OPTIONS.findIndex(opt => opt.id === selectedId);
          let nextIdx = idx;
          if (event.key === "ArrowDown" || event.key === "ArrowRight") nextIdx = (idx + 1) % OPTIONS.length;
          else if (event.key === "ArrowUp" || event.key === "ArrowLeft") nextIdx = (idx - 1 + OPTIONS.length) % OPTIONS.length;
          else if (event.key === "Home") nextIdx = 0;
          else if (event.key === "End") nextIdx = OPTIONS.length - 1;
          else return;
          event.preventDefault();
          selectedId = OPTIONS[nextIdx].id;
          noticeText = "";
          renderState(`decision-radio-${selectedId}`);
        });

        for (const opt of OPTIONS) {
          const isSelected = opt.id === selectedId;
          const card = el("article", "naraApprovalCard");
          card.dataset.testid = `decision-option-${opt.id}`;
          if (isSelected) card.dataset.selected = "true";

          const pickBtn = el("button", "naraGalleryOptionBtn");
          pickBtn.type = "button";
          pickBtn.dataset.testid = `decision-radio-${opt.id}`;
          pickBtn.setAttribute("role", "radio");
          pickBtn.setAttribute("aria-checked", String(isSelected));
          pickBtn.tabIndex = isSelected ? 0 : -1;
          pickBtn.addEventListener("click", () => {
            selectedId = opt.id;
            noticeText = "";
            renderState(`decision-radio-${opt.id}`);
          });

          const check = el("span", "nck");
          check.dataset.checked = String(isSelected);
          check.setAttribute("aria-hidden", "true");
          check.innerHTML = iconMarkup("ok", 12);

          const meta = el("span", "naraGalleryOptionMeta");
          const titleRow = el("span", "naraGalleryOptionTitleRow");
          titleRow.append(el("strong", "naraApprovalTitle", opt.title));
          if (opt.recommended) titleRow.append(makeBadge("추천", "blue"));
          if (opt.splitPick && !agree) titleRow.append(makeBadge("교차 확인 선택", "neutral"));
          meta.append(titleRow, el("span", "naraGalleryOptionSummary", opt.summary));
          pickBtn.append(check, meta);

          const details = el("div", "naraApprovalReason");
          opt.rows.forEach(([k, v]) => details.append(makeMetaRow(k, v)));
          card.append(pickBtn, details);
          group.append(card);
        }

        list.append(group);

        const unverified = el("div", "naraApprovalReason naraGalleryUnverified");
        unverified.dataset.testid = "decision-unverified";
        const warnIcon = el("i", "ld");
        warnIcon.innerHTML = iconMarkup("warn", 14);
        unverified.append(warnIcon, el("span", "", UNVERIFIED_TEXT));
        list.append(unverified);

        scrollEl.replaceChildren(list);

        const approveBtn = makeButton(`${selected.title} 승인`, "b p sm", "decision-approve-btn", () => {
          cardState = "committed";
          noticeText = "";
          renderState("decision-reopen-btn");
        });
        const dismissBtn = makeButton("닫기", "b sm", "decision-dismiss-btn", () => {
          cardState = "cancelled";
          noticeText = "";
          renderState("decision-reopen-btn");
        });
        actionsEl.replaceChildren(approveBtn, dismissBtn);
        if (restoreTestId) focusTestId(dock, restoreTestId, "decision-approve-btn");
      };

      renderState();
      return dock;
    };

    observeConversation({
      initialKey: OLD_TOPIC,
      renamedTopic: TOPIC,
      isReady: () => Boolean(
        typeof NaraIcons !== "undefined" &&
        document.querySelector(".chat > .compose") &&
        document.querySelector(".historyLog article"),
      ),
      isStale: () => {
        const article = document.querySelector(".historyLog article");
        return !dockRef || !dockRef.isConnected || article?.dataset.naraGalleryTopic !== TOPIC;
      },
      onMount: (schedule) => {
        if (!collapsedTried) {
          collapsedTried = true;
          if (collapseRightPanelIfOpen("aside, .dock, .inspector, section", "호환성 검사")) {
            schedule();
            return false;
          }
        }
        applyChatContext({
          topic: TOPIC,
          pairs: [{
            q: "업로드가 끝난 파일을 어떻게 보관할까요?",
            a: "두 가지 보관 방식을 정리했어요. 비교한 뒤 골라 주세요.",
          }],
          compactLog: window.innerHeight > 440,
          renamedNodes,
        });
        if (!dockRef) dockRef = buildDock();
        if (cleanupDock) cleanupDock();
        cleanupDock = mountDockInChat(dockRef, getFraction);
        return Boolean(cleanupDock);
      },
      onUnmount: () => {
        if (cleanupDock) {
          cleanupDock();
          cleanupDock = null;
        }
        if (dockRef) dockRef.remove();
        clearChatClasses();
        restoreRenamedNodes(renamedNodes);
        collapsedTried = false;
      },
    });
  };

  const runners = {
    swarm: initSwarm,
    draft: initDraft,
    firstRun: initFirstRun,
    decision: initDecision,
  };
  if (Object.hasOwn(runners, gallery)) runners[gallery]();
})();
