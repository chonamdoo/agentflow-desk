---- MODULE FileViewer ----
EXTENDS Integers, Sequences, FiniteSets, TLC

CONSTANTS Reqs, Shares, MaxTime, AuthRoot

Sensitive == {"install_tok", "bearer_tok", "cookie_tok", "grant_tok"}
SandboxPayloads == {"public", "script", "ext_net", "token_url"}
SandboxBlockScript(p) == p = "script"
SandboxBlockNet(p) == p = "ext_net"
SandboxBlockToken(p) == p = "token_url"
SandboxFilterAllowsObs(p) ==
    ~SandboxBlockScript(p) /\ ~SandboxBlockNet(p) /\ ~SandboxBlockToken(p)
SandboxNextScript(cur, p) == cur \/ (p = "script" /\ ~SandboxBlockScript(p))
SandboxNextNet(cur, p) == cur \/ (p = "ext_net" /\ ~SandboxBlockNet(p))
SandboxNextObs(cur, p, pubTag) ==
    IF p = "public" /\ SandboxFilterAllowsObs(p)
    THEN cur \cup {pubTag}
    ELSE IF p = "token_url" /\ ~SandboxBlockToken(p)
    THEN cur \cup {"grant_tok"}
    ELSE cur
ReadOnlyAllowsLedgerWrite == FALSE
ReadOnlyAllowsSideEffect == FALSE
ExecOpenAllowed(warned, confirmed) == warned /\ confirmed

VARIABLES
    now,
    epoch,
    crashed,
    crashCount,
    rootId,
    parentSafe,
    fileIdNow,
    fileVerNow,
    fileNlink,
    fileProtected,
    filePermitted,
    faultParentSwapped,
    faultFileReplaced,
    faultHardlink,
    faultProtected,
    reqState,
    reqGen,
    reqProj,
    reqAction,
    pinnedRoot,
    ancestorsOk,
    nlinkAtCopy,
    nlinkAtRecheck,
    idAtCopy,
    idAfterCopy,
    protectedAtCopy,
    protectedAtRecheck,
    listedOk,
    grantRevoked,
    grantExpiry,
    grantEpoch,
    grantProj,
    grantAction,
    grantAuth,
    grantCap,
    grantScope,
    sentChunks,
    sendAuth,
    sendCap,
    sendScope,
    sendGrantProj,
    sendReqProj,
    sendUiProj,
    sendGrantAction,
    sendReqAction,
    sendTime,
    sendExpiry,
    sendGrantEpoch,
    sendSysEpoch,
    sendRevoked,
    sandboxObs,
    sandboxTried,
    blockedScripts,
    blockedNet,
    untrustedNet,
    scriptEnabled,
    rFileLen,
    rSnapVer,
    deliveredChunks,
    galleryLen,
    galleryIdx,
    gallerySelected,
    galleryCounter,
    zoom,
    viewerPhase,
    uiGen,
    uiItem,
    uiProj,
    uiVer,
    committedGen,
    committedItem,
    committedVer,
    committedPhase,
    activePlayers,
    clientGrant,
    viewerTemp,
    shareActive,
    shareExpiry,
    deltaLedger,
    deltaSessions,
    deltaDbWrites,
    deltaSends,
    deltaModelCalls,
    readOps,
    ledgerVersion,
    execSelected,
    execWarned,
    execConfirmed,
    execOpened,
    execAutoOpened,
    execExecuted,
    readonlyViewed,
    readonlyExported,
    readonlyForSend

vars == <<
    now, epoch, crashed, crashCount,
    rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
    faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
    reqState, reqGen, reqProj, reqAction,
    pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
    idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
    grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
    sentChunks, sendAuth, sendCap, sendScope,
    sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
    sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
    sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
    rFileLen, rSnapVer, deliveredChunks,
    galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
    viewerPhase, uiGen, uiItem, uiProj, uiVer,
    committedGen, committedItem, committedVer, committedPhase,
    activePlayers, clientGrant, viewerTemp,
    shareActive, shareExpiry,
    deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
    readOps, ledgerVersion,
    execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted,
    readonlyViewed, readonlyExported, readonlyForSend
>>

Init ==
    /\ now = 0
    /\ epoch = 0
    /\ crashed = FALSE
    /\ crashCount = 0
    /\ rootId = AuthRoot
    /\ parentSafe = TRUE
    /\ fileIdNow = 1
    /\ fileVerNow = 1
    /\ fileNlink = 1
    /\ fileProtected = FALSE
    /\ filePermitted = TRUE
    /\ faultParentSwapped = FALSE
    /\ faultFileReplaced = FALSE
    /\ faultHardlink = FALSE
    /\ faultProtected = FALSE
    /\ reqState = [r \in Reqs |-> "idle"]
    /\ reqGen = [r \in Reqs |-> 0]
    /\ reqProj = [r \in Reqs |-> 1]
    /\ reqAction = [r \in Reqs |-> "read"]
    /\ pinnedRoot = [r \in Reqs |-> 0]
    /\ ancestorsOk = [r \in Reqs |-> FALSE]
    /\ nlinkAtCopy = [r \in Reqs |-> 0]
    /\ nlinkAtRecheck = [r \in Reqs |-> 0]
    /\ idAtCopy = [r \in Reqs |-> 0]
    /\ idAfterCopy = [r \in Reqs |-> 0]
    /\ protectedAtCopy = [r \in Reqs |-> FALSE]
    /\ protectedAtRecheck = [r \in Reqs |-> FALSE]
    /\ listedOk = [r \in Reqs |-> FALSE]
    /\ grantRevoked = [r \in Reqs |-> FALSE]
    /\ grantExpiry = [r \in Reqs |-> 1]
    /\ grantEpoch = [r \in Reqs |-> 0]
    /\ grantProj = [r \in Reqs |-> 1]
    /\ grantAction = [r \in Reqs |-> "read"]
    /\ grantAuth = [r \in Reqs |-> FALSE]
    /\ grantCap = [r \in Reqs |-> FALSE]
    /\ grantScope = [r \in Reqs |-> FALSE]
    /\ sentChunks = [r \in Reqs |-> 0]
    /\ sendAuth = [r \in Reqs |-> FALSE]
    /\ sendCap = [r \in Reqs |-> FALSE]
    /\ sendScope = [r \in Reqs |-> FALSE]
    /\ sendGrantProj = [r \in Reqs |-> 0]
    /\ sendReqProj = [r \in Reqs |-> 0]
    /\ sendUiProj = [r \in Reqs |-> 0]
    /\ sendGrantAction = [r \in Reqs |-> "none"]
    /\ sendReqAction = [r \in Reqs |-> "none"]
    /\ sendTime = [r \in Reqs |-> 0]
    /\ sendExpiry = [r \in Reqs |-> 0]
    /\ sendGrantEpoch = [r \in Reqs |-> 0]
    /\ sendSysEpoch = [r \in Reqs |-> 0]
    /\ sendRevoked = [r \in Reqs |-> FALSE]
    /\ sandboxObs = {}
    /\ sandboxTried = {}
    /\ blockedScripts = FALSE
    /\ blockedNet = FALSE
    /\ untrustedNet = FALSE
    /\ scriptEnabled = FALSE
    /\ rFileLen = [r \in Reqs |-> 4]
    /\ rSnapVer = [r \in Reqs |-> 1]
    /\ deliveredChunks = [r \in Reqs |-> <<>>]
    /\ galleryLen = 2
    /\ galleryIdx = 0
    /\ gallerySelected = 1
    /\ galleryCounter = 1
    /\ zoom = 1
    /\ viewerPhase = "Closed"
    /\ uiGen = 0
    /\ uiItem = 1
    /\ uiProj = 1
    /\ uiVer = 1
    /\ committedGen = -1
    /\ committedItem = -1
    /\ committedVer = -1
    /\ committedPhase = "Closed"
    /\ activePlayers = {}
    /\ clientGrant = 0
    /\ viewerTemp = FALSE
    /\ shareActive = [s \in Shares |-> FALSE]
    /\ shareExpiry = [s \in Shares |-> 1]
    /\ deltaLedger = 0
    /\ deltaSessions = 0
    /\ deltaDbWrites = 0
    /\ deltaSends = 0
    /\ deltaModelCalls = 0
    /\ readOps = 0
    /\ ledgerVersion = 0
    /\ execSelected = FALSE
    /\ execWarned = FALSE
    /\ execConfirmed = FALSE
    /\ execOpened = FALSE
    /\ execAutoOpened = FALSE
    /\ execExecuted = FALSE
    /\ readonlyViewed = FALSE
    /\ readonlyExported = FALSE
    /\ readonlyForSend = FALSE

OpenReq(r) ==
    /\ ~crashed
    /\ reqState[r] = "idle"
    /\ (r = 1 \/ reqState[1] /= "idle")
    /\ filePermitted /\ ~fileProtected
    /\ LET nextGen == IF viewerPhase = "Closed" THEN uiGen + 1 ELSE uiGen
       IN
       /\ reqState' = [reqState EXCEPT ![r] = "listed"]
       /\ reqGen' = [reqGen EXCEPT ![r] = nextGen]
       /\ reqProj' = [reqProj EXCEPT ![r] = uiProj]
       /\ reqAction' = [reqAction EXCEPT ![r] = "read"]
       /\ listedOk' = [listedOk EXCEPT ![r] = TRUE]
       /\ viewerPhase' = IF viewerPhase = "Closed" THEN "Opening" ELSE viewerPhase
       /\ uiGen' = nextGen
       /\ clientGrant' = IF viewerPhase = "Closed" THEN 1 ELSE clientGrant
       /\ viewerTemp' = TRUE
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        uiItem, uiProj, uiVer, committedGen, committedItem, committedVer, committedPhase,
        activePlayers, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

PinAndCopy(r) ==
    /\ ~crashed
    /\ reqState[r] = "listed"
    /\ IF rootId = AuthRoot /\ parentSafe /\ fileNlink = 1 /\ ~fileProtected
       THEN
           /\ reqState' = [reqState EXCEPT ![r] = "copied"]
           /\ pinnedRoot' = [pinnedRoot EXCEPT ![r] = rootId]
           /\ ancestorsOk' = [ancestorsOk EXCEPT ![r] = parentSafe]
           /\ nlinkAtCopy' = [nlinkAtCopy EXCEPT ![r] = fileNlink]
           /\ idAtCopy' = [idAtCopy EXCEPT ![r] = fileIdNow]
           /\ idAfterCopy' = [idAfterCopy EXCEPT ![r] = fileIdNow]
           /\ protectedAtCopy' = [protectedAtCopy EXCEPT ![r] = fileProtected]
           /\ rSnapVer' = [rSnapVer EXCEPT ![r] = fileVerNow]
       ELSE
           /\ reqState' = [reqState EXCEPT ![r] = "rejected"]
           /\ UNCHANGED <<pinnedRoot, ancestorsOk, nlinkAtCopy,
                          idAtCopy, idAfterCopy, protectedAtCopy, rSnapVer>>
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqGen, reqProj, reqAction, nlinkAtRecheck, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

RecheckAndIssue(r) ==
    /\ ~crashed
    /\ reqState[r] = "copied"
    /\ IF pinnedRoot[r] = AuthRoot /\ parentSafe /\ fileNlink = 1
          /\ idAtCopy[r] = fileIdNow /\ ~fileProtected
          /\ now < grantExpiry[r] /\ ~grantRevoked[r] /\ grantEpoch[r] = epoch
          /\ reqProj[r] = uiProj /\ viewerPhase /= "Closed"
       THEN
           /\ reqState' = [reqState EXCEPT ![r] = "streaming"]
           /\ nlinkAtRecheck' = [nlinkAtRecheck EXCEPT ![r] = fileNlink]
           /\ idAfterCopy' = [idAfterCopy EXCEPT ![r] = fileIdNow]
           /\ protectedAtRecheck' = [protectedAtRecheck EXCEPT ![r] = fileProtected]
           /\ grantProj' = [grantProj EXCEPT ![r] = reqProj[r]]
           /\ grantAction' = [grantAction EXCEPT ![r] = reqAction[r]]
           /\ grantAuth' = [grantAuth EXCEPT ![r] = (pinnedRoot[r] = AuthRoot /\ parentSafe /\ fileNlink = 1 /\ ~fileProtected)]
           /\ grantCap' = [grantCap EXCEPT ![r] = (idAtCopy[r] = fileIdNow /\ now < grantExpiry[r] /\ ~grantRevoked[r] /\ grantEpoch[r] = epoch)]
           /\ grantScope' = [grantScope EXCEPT ![r] = (reqProj[r] = uiProj /\ reqAction[r] = "read" /\ viewerPhase /= "Closed")]
           /\ activePlayers' = activePlayers \cup {r}
       ELSE
           /\ reqState' = [reqState EXCEPT ![r] = "rejected"]
           /\ UNCHANGED <<nlinkAtRecheck, idAfterCopy, protectedAtRecheck, grantProj, grantAction, grantAuth, grantCap, grantScope, activePlayers>>
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, idAtCopy, protectedAtCopy, listedOk,
        grantRevoked, grantExpiry, grantEpoch,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

SendChunk(r) ==
    /\ ~crashed
    /\ reqState[r] = "streaming"
    /\ sentChunks[r] < 2
    /\ ~grantRevoked[r]
    /\ grantEpoch[r] = epoch
    /\ now < grantExpiry[r]
    /\ grantProj[r] = uiProj
    /\ grantProj[r] = reqProj[r]
    /\ grantAction[r] = reqAction[r]
    /\ grantAuth[r]
    /\ grantCap[r]
    /\ grantScope[r]
    /\ viewerPhase /= "Closed"
    /\ rSnapVer[r] = fileVerNow
    /\ LET cStart == IF sentChunks[r] = 0 THEN 0 ELSE 2
           cEnd   == IF sentChunks[r] = 0 THEN 1 ELSE 3
           chunk  == [start |-> cStart, end |-> cEnd, len |-> cEnd - cStart + 1,
                      etag |-> rSnapVer[r], ver |-> rSnapVer[r]]
           nextCount == sentChunks[r] + 1
       IN
       /\ sentChunks' = [sentChunks EXCEPT ![r] = nextCount]
       /\ deliveredChunks' = [deliveredChunks EXCEPT ![r] = Append(@, chunk)]
       /\ sendAuth' = [sendAuth EXCEPT ![r] = (grantAuth[r] /\ ~grantRevoked[r])]
       /\ sendCap' = [sendCap EXCEPT ![r] = (grantCap[r] /\ now < grantExpiry[r] /\ grantEpoch[r] = epoch)]
       /\ sendScope' = [sendScope EXCEPT ![r] = (grantScope[r] /\ grantProj[r] = reqProj[r] /\ grantProj[r] = uiProj /\ grantAction[r] = reqAction[r])]
       /\ sendGrantProj' = [sendGrantProj EXCEPT ![r] = grantProj[r]]
       /\ sendReqProj' = [sendReqProj EXCEPT ![r] = reqProj[r]]
       /\ sendUiProj' = [sendUiProj EXCEPT ![r] = uiProj]
       /\ sendGrantAction' = [sendGrantAction EXCEPT ![r] = grantAction[r]]
       /\ sendReqAction' = [sendReqAction EXCEPT ![r] = reqAction[r]]
       /\ sendTime' = [sendTime EXCEPT ![r] = now]
       /\ sendExpiry' = [sendExpiry EXCEPT ![r] = grantExpiry[r]]
       /\ sendGrantEpoch' = [sendGrantEpoch EXCEPT ![r] = grantEpoch[r]]
       /\ sendSysEpoch' = [sendSysEpoch EXCEPT ![r] = epoch]
       /\ sendRevoked' = [sendRevoked EXCEPT ![r] = grantRevoked[r]]
       /\ IF nextCount = 2
          THEN
              /\ reqState' = [reqState EXCEPT ![r] = "done"]
              /\ activePlayers' = activePlayers \ {r}
          ELSE
              UNCHANGED <<reqState, activePlayers>>
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled, rFileLen, rSnapVer,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

CommitUI(r) ==
    /\ ~crashed
    /\ reqState[r] \in {"streaming", "done"}
    /\ sentChunks[r] >= 1
    /\ reqGen[r] = uiGen
    /\ reqProj[r] = uiProj
    /\ rSnapVer[r] = uiVer
    /\ viewerPhase = "Opening"
    /\ viewerPhase' = "Showing"
    /\ committedGen' = reqGen[r]
    /\ committedItem' = uiItem
    /\ committedVer' = rSnapVer[r]
    /\ committedPhase' = "Opening"
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        uiGen, uiItem, uiProj, uiVer,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

RenderSandbox(r) ==
    /\ ~crashed
    /\ reqState[r] \in {"streaming", "done"}
    /\ viewerPhase = "Showing"
    /\ LET pubTag == IF rSnapVer[r] = 1 THEN "pub_doc_v1" ELSE "pub_doc_v2"
       IN
       /\ pubTag \notin sandboxObs
       /\ sandboxObs' = SandboxNextObs(sandboxObs, "public", pubTag)
       /\ scriptEnabled' = SandboxNextScript(scriptEnabled, "public")
       /\ untrustedNet' = SandboxNextNet(untrustedNet, "public")
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxTried, blockedScripts, blockedNet,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

CleanFeatureReady ==
    /\ ~crashed
    /\ viewerPhase = "Showing"
    /\ ~faultParentSwapped /\ ~faultHardlink /\ ~faultProtected /\ ~faultFileReplaced /\ crashCount = 0
    /\ \A r \in Reqs : reqState[r] = "done"
    /\ \A s \in Shares : ~shareActive[s]
    /\ galleryLen = 2 /\ galleryIdx = 0 /\ zoom = 1
    /\ now = 0
    /\ epoch = 0
    /\ uiProj = 1
    /\ "pub_doc_v1" \in sandboxObs

SandboxAttempt(p) ==
    /\ CleanFeatureReady
    /\ p \in SandboxPayloads
    /\ p \notin sandboxTried
    /\ sandboxTried' = sandboxTried \cup {p}
    /\ sandboxObs' = SandboxNextObs(sandboxObs, p, "pub_doc")
    /\ scriptEnabled' = SandboxNextScript(scriptEnabled, p)
    /\ untrustedNet' = SandboxNextNet(untrustedNet, p)
    /\ blockedScripts' = (blockedScripts \/ (p = "script" /\ SandboxBlockScript(p)))
    /\ blockedNet' = (blockedNet \/ (p \in {"ext_net", "token_url"} /\ (SandboxBlockNet(p) \/ SandboxBlockToken(p))))
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

StopRevokedOrExpiredStream(r) ==
    /\ ~crashed
    /\ reqState[r] = "streaming"
    /\ (grantRevoked[r]
        \/ grantEpoch[r] /= epoch
        \/ now >= grantExpiry[r]
        \/ rSnapVer[r] /= fileVerNow
        \/ grantProj[r] /= uiProj
        \/ reqProj[r] /= uiProj
        \/ viewerPhase = "Closed")
    /\ reqState' = [reqState EXCEPT ![r] = "rejected"]
    /\ activePlayers' = activePlayers \ {r}
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

GalleryNext ==
    /\ ~crashed
    /\ viewerPhase = "Showing"
    /\ ~faultParentSwapped /\ ~faultHardlink /\ ~faultProtected /\ ~faultFileReplaced /\ crashCount = 0
    /\ \A r \in Reqs : reqState[r] \in {"done", "rejected"}
    /\ \A s \in Shares : ~shareActive[s]
    /\ readOps = 0 /\ ~execSelected /\ sandboxTried = {}
    /\ galleryLen > 0
    /\ galleryIdx + 1 < galleryLen
    /\ galleryIdx' = galleryIdx + 1
    /\ gallerySelected' = galleryIdx + 2
    /\ galleryCounter' = galleryIdx + 2
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

GalleryPrev ==
    /\ ~crashed
    /\ viewerPhase = "Showing"
    /\ ~faultParentSwapped /\ ~faultHardlink /\ ~faultProtected /\ ~faultFileReplaced /\ crashCount = 0
    /\ \A r \in Reqs : reqState[r] \in {"done", "rejected"}
    /\ \A s \in Shares : ~shareActive[s]
    /\ readOps = 0 /\ ~execSelected /\ sandboxTried = {}
    /\ galleryLen > 0
    /\ galleryIdx > 0
    /\ galleryIdx' = galleryIdx - 1
    /\ gallerySelected' = galleryIdx
    /\ galleryCounter' = galleryIdx
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

GalleryZoom ==
    /\ ~crashed
    /\ viewerPhase = "Showing"
    /\ ~faultParentSwapped /\ ~faultHardlink /\ ~faultProtected /\ ~faultFileReplaced /\ crashCount = 0
    /\ \A r \in Reqs : reqState[r] \in {"done", "rejected"}
    /\ \A s \in Shares : ~shareActive[s]
    /\ readOps = 0 /\ ~execSelected /\ sandboxTried = {}
    /\ galleryLen > 0
    /\ zoom' = IF zoom = 1 THEN 2 ELSE 1
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

GalleryDelete ==
    /\ ~crashed
    /\ viewerPhase = "Showing"
    /\ ~faultParentSwapped /\ ~faultHardlink /\ ~faultProtected /\ ~faultFileReplaced /\ crashCount = 0
    /\ \A r \in Reqs : reqState[r] \in {"done", "rejected"}
    /\ \A s \in Shares : ~shareActive[s]
    /\ readOps = 0 /\ ~execSelected /\ sandboxTried = {}
    /\ galleryLen > 0
    /\ LET newLen == galleryLen - 1
           newIdx == IF newLen = 0 THEN -1
                     ELSE IF galleryIdx >= newLen THEN newLen - 1
                     ELSE galleryIdx
       IN
       /\ galleryLen' = newLen
       /\ galleryIdx' = newIdx
       /\ gallerySelected' = IF newLen = 0 THEN 0 ELSE newIdx + 1
       /\ galleryCounter' = IF newLen = 0 THEN 0 ELSE newIdx + 1
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

ReadOnlyView ==
    /\ CleanFeatureReady
    /\ readOps = 0
    /\ readonlyViewed' = TRUE
    /\ readOps' = readOps + 1
    /\ ledgerVersion' = IF ReadOnlyAllowsLedgerWrite THEN ledgerVersion + 1 ELSE ledgerVersion
    /\ deltaLedger' = IF ReadOnlyAllowsLedgerWrite THEN deltaLedger + 1 ELSE deltaLedger
    /\ deltaSessions' = IF ReadOnlyAllowsSideEffect THEN deltaSessions + 1 ELSE deltaSessions
    /\ deltaDbWrites' = IF ReadOnlyAllowsSideEffect THEN deltaDbWrites + 1 ELSE deltaDbWrites
    /\ deltaSends' = IF ReadOnlyAllowsSideEffect THEN deltaSends + 1 ELSE deltaSends
    /\ deltaModelCalls' = IF ReadOnlyAllowsSideEffect THEN deltaModelCalls + 1 ELSE deltaModelCalls
    /\ readonlyExported' = IF ReadOnlyAllowsSideEffect THEN TRUE ELSE readonlyExported
    /\ readonlyForSend' = IF ReadOnlyAllowsSideEffect THEN TRUE ELSE readonlyForSend
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted
        >>

SelectExecutable ==
    /\ CleanFeatureReady
    /\ ~execSelected
    /\ execSelected' = TRUE
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

WarnExecutable ==
    /\ CleanFeatureReady
    /\ execSelected /\ ~execWarned
    /\ execWarned' = TRUE
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

ConfirmExecutable ==
    /\ CleanFeatureReady
    /\ execSelected /\ execWarned /\ ~execConfirmed
    /\ execConfirmed' = TRUE
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

OpenExecutable ==
    /\ CleanFeatureReady
    /\ execSelected /\ execWarned /\ execConfirmed /\ ~execOpened
    /\ execOpened' = ExecOpenAllowed(execWarned, execConfirmed)
    /\ execAutoOpened' = (execAutoOpened \/ ~ExecOpenAllowed(execWarned, execConfirmed))
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

SwapParent ==
    /\ ~crashed
    /\ ~faultParentSwapped /\ ~faultHardlink /\ ~faultProtected /\ ~faultFileReplaced
    /\ \E r \in Reqs : reqState[r] \in {"listed", "copied"}
    /\ faultParentSwapped' = TRUE
    /\ parentSafe' = FALSE
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

Hardlink ==
    /\ ~crashed
    /\ ~faultParentSwapped /\ ~faultHardlink /\ ~faultProtected /\ ~faultFileReplaced
    /\ \E r \in Reqs : reqState[r] \in {"listed", "copied"}
    /\ faultHardlink' = TRUE
    /\ fileNlink' = 2
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

ProtectedEntry ==
    /\ ~crashed
    /\ ~faultParentSwapped /\ ~faultHardlink /\ ~faultProtected /\ ~faultFileReplaced
    /\ \E r \in Reqs : reqState[r] \in {"listed", "copied"}
    /\ faultProtected' = TRUE
    /\ fileProtected' = TRUE
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

ReplaceFile ==
    /\ ~crashed
    /\ ~faultParentSwapped /\ ~faultHardlink /\ ~faultProtected /\ ~faultFileReplaced
    /\ \E r \in Reqs : reqState[r] \in {"listed", "copied", "streaming"}
    /\ faultFileReplaced' = TRUE
    /\ fileIdNow' = 2
    /\ fileVerNow' = 2
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

SwitchProject ==
    /\ ~crashed
    /\ viewerPhase /= "Closed"
    /\ \E r \in Reqs : reqState[r] \in {"listed", "copied", "streaming"}
    /\ uiProj = 1
    /\ uiProj' = 2
    /\ uiGen' = uiGen + 1
    /\ committedGen' = -1
    /\ committedItem' = -1
    /\ committedVer' = -1
    /\ committedPhase' = "Closed"
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiItem, uiVer,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

RevokeGrant(r) ==
    /\ ~crashed
    /\ ~grantRevoked[r]
    /\ reqState[r] \in {"listed", "copied", "streaming"}
    /\ grantRevoked' = [grantRevoked EXCEPT ![r] = TRUE]
    /\ epoch' = epoch + 1
    /\ UNCHANGED <<
        now, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

CreateShare(s) ==
    /\ ~crashed
    /\ ~shareActive[s]
    /\ viewerPhase = "Showing"
    /\ now < MaxTime
    /\ shareActive' = [shareActive EXCEPT ![s] = TRUE]
    /\ shareExpiry' = [shareExpiry EXCEPT ![s] = now + 1]
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

SweepExpiredShare(s) ==
    /\ ~crashed
    /\ shareActive[s]
    /\ now >= shareExpiry[s]
    /\ shareActive' = [shareActive EXCEPT ![s] = FALSE]
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

CloseViewer ==
    /\ ~crashed
    /\ viewerPhase /= "Closed"
    /\ viewerPhase' = "Closed"
    /\ uiGen' = uiGen + 1
    /\ activePlayers' = {}
    /\ clientGrant' = 0
    /\ viewerTemp' = FALSE
    /\ committedGen' = -1
    /\ committedItem' = -1
    /\ committedVer' = -1
    /\ committedPhase' = "Closed"
    /\ reqState' = [r \in Reqs |-> IF reqState[r] \in {"listed", "copied", "streaming"} THEN "rejected" ELSE reqState[r]]
    /\ UNCHANGED <<
        now, epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        uiItem, uiProj, uiVer, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

Crash ==
    /\ ~crashed
    /\ crashCount < 1
    /\ ((\E r \in Reqs : reqState[r] = "streaming") \/ (\E s \in Shares : shareActive[s]))
    /\ crashed' = TRUE
    /\ crashCount' = crashCount + 1
    /\ UNCHANGED <<
        now, epoch,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

RestartCleanup ==
    /\ crashed
    /\ crashed' = FALSE
    /\ viewerPhase' = "Closed"
    /\ uiGen' = uiGen + 1
    /\ activePlayers' = {}
    /\ clientGrant' = 0
    /\ viewerTemp' = FALSE
    /\ committedGen' = -1
    /\ committedItem' = -1
    /\ committedVer' = -1
    /\ committedPhase' = "Closed"
    /\ reqState' = [r \in Reqs |-> IF reqState[r] \in {"listed", "copied", "streaming"} THEN "rejected" ELSE reqState[r]]
    /\ shareActive' = [s \in Shares |-> IF shareActive[s] /\ now >= shareExpiry[s] THEN FALSE ELSE shareActive[s]]
    /\ UNCHANGED <<
        now, epoch, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        uiItem, uiProj, uiVer, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

AdvanceTime ==
    /\ ~crashed
    /\ now < MaxTime
    /\ now' = now + 1
    /\ UNCHANGED <<
        epoch, crashed, crashCount,
        rootId, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, faultHardlink, faultProtected,
        reqState, reqGen, reqProj, reqAction,
        pinnedRoot, ancestorsOk, nlinkAtCopy, nlinkAtRecheck,
        idAtCopy, idAfterCopy, protectedAtCopy, protectedAtRecheck, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantProj, grantAction, grantAuth, grantCap, grantScope,
        sentChunks, sendAuth, sendCap, sendScope,
        sendGrantProj, sendReqProj, sendUiProj, sendGrantAction, sendReqAction,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, sandboxTried, blockedScripts, blockedNet, untrustedNet, scriptEnabled,
        rFileLen, rSnapVer, deliveredChunks,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiProj, uiVer,
        committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        readOps, ledgerVersion,
        execSelected, execWarned, execConfirmed, execOpened, execAutoOpened, execExecuted, readonlyViewed, readonlyExported, readonlyForSend
        >>

TerminalIdle ==
    /\ ~crashed
    /\ now = MaxTime
    /\ \A r \in Reqs : reqState[r] /= "streaming"
    /\ \A s \in Shares : ~shareActive[s]
    /\ UNCHANGED vars

CleanupAction ==
    \/ \E r \in Reqs : StopRevokedOrExpiredStream(r)
    \/ \E s \in Shares : SweepExpiredShare(s)

Next ==
    \/ \E r \in Reqs : OpenReq(r)
    \/ \E r \in Reqs : PinAndCopy(r)
    \/ \E r \in Reqs : RecheckAndIssue(r)
    \/ \E r \in Reqs : SendChunk(r)
    \/ \E r \in Reqs : CommitUI(r)
    \/ \E r \in Reqs : RenderSandbox(r)
    \/ \E p \in SandboxPayloads : SandboxAttempt(p)
    \/ \E r \in Reqs : RevokeGrant(r)
    \/ \E r \in Reqs : StopRevokedOrExpiredStream(r)
    \/ \E s \in Shares : CreateShare(s)
    \/ \E s \in Shares : SweepExpiredShare(s)
    \/ GalleryNext
    \/ GalleryPrev
    \/ GalleryZoom
    \/ GalleryDelete
    \/ ReadOnlyView
    \/ SelectExecutable
    \/ WarnExecutable
    \/ ConfirmExecutable
    \/ OpenExecutable
    \/ SwapParent
    \/ Hardlink
    \/ ProtectedEntry
    \/ ReplaceFile
    \/ SwitchProject
    \/ CloseViewer
    \/ Crash
    \/ RestartCleanup
    \/ AdvanceTime
    \/ TerminalIdle

Spec ==
    Init /\ [][Next]_vars
    /\ WF_vars(AdvanceTime)
    /\ WF_vars(CleanupAction)
    /\ WF_vars(RestartCleanup)

F1_PathContainment ==
    \A r \in Reqs :
        /\ (listedOk[r] => filePermitted)
        /\ (reqState[r] \in {"streaming", "done"} =>
            (pinnedRoot[r] = AuthRoot
             /\ ancestorsOk[r]
             /\ nlinkAtCopy[r] = 1
             /\ nlinkAtRecheck[r] = 1
             /\ idAtCopy[r] = idAfterCopy[r]
             /\ ~protectedAtCopy[r]
             /\ ~protectedAtRecheck[r]))

F2_GrantScope ==
    \A r \in Reqs :
        sentChunks[r] > 0 =>
            (sendAuth[r] /\ sendCap[r] /\ sendScope[r]
             /\ sendGrantProj[r] = sendReqProj[r]
             /\ sendGrantProj[r] = sendUiProj[r]
             /\ sendGrantAction[r] = sendReqAction[r]
             /\ sendTime[r] < sendExpiry[r]
             /\ sendGrantEpoch[r] = sendSysEpoch[r]
             /\ ~sendRevoked[r])

F3_SandboxIsolation ==
    (sandboxObs \cap Sensitive = {}) /\ ~untrustedNet /\ ~scriptEnabled

F4_ByteRangeConsistency ==
    \A r \in Reqs :
        /\ \A i \in 1..Len(deliveredChunks[r]) :
            LET c == deliveredChunks[r][i]
            IN (0 <= c.start /\ c.start <= c.end /\ c.end < rFileLen[r]
                /\ c.len = c.end - c.start + 1
                /\ c.etag = rSnapVer[r]
                /\ c.ver = rSnapVer[r])
        /\ (Len(deliveredChunks[r]) = 2 =>
            (deliveredChunks[r][1].ver = deliveredChunks[r][2].ver
             /\ deliveredChunks[r][1].end < deliveredChunks[r][2].start))

F5_GalleryBounds ==
    /\ (galleryLen > 0 =>
        (0 <= galleryIdx /\ galleryIdx < galleryLen
         /\ gallerySelected = galleryIdx + 1
         /\ galleryCounter = galleryIdx + 1
         /\ zoom \in {1, 2}))
    /\ (galleryLen = 0 => (galleryIdx = -1 /\ gallerySelected = 0 /\ galleryCounter = 0))

F6_Lifecycle ==
    /\ (committedGen >= 0 =>
        (committedGen = uiGen /\ committedItem = uiItem /\ committedVer = uiVer /\ viewerPhase /= "Closed"))
    /\ (viewerPhase = "Closed" => (activePlayers = {} /\ clientGrant = 0 /\ ~viewerTemp))

F7_ReadOnlyAndExec ==
    /\ ledgerVersion = 0
    /\ deltaLedger = 0 /\ deltaSessions = 0 /\ deltaDbWrites = 0 /\ deltaSends = 0 /\ deltaModelCalls = 0
    /\ (readOps > 0 => (ledgerVersion = 0 /\ ~readonlyExported /\ ~readonlyForSend))
    /\ (execOpened => (execSelected /\ execWarned /\ execConfirmed))
    /\ (execConfirmed => (execSelected /\ execWarned))
    /\ (execWarned => execSelected)
    /\ ~execAutoOpened /\ ~execExecuted /\ ~readonlyExported /\ ~readonlyForSend

RevokedStopsStream ==
    \A r \in Reqs : ((grantRevoked[r] \/ grantEpoch[r] /= epoch) ~> (reqState[r] /= "streaming"))

ExpiredShareDeleted ==
    \A s \in Shares : ((shareActive[s] /\ now >= shareExpiry[s]) ~> ~shareActive[s])

====
