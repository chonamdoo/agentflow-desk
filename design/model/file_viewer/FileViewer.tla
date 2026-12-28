---- MODULE FileViewer ----
EXTENDS Integers, FiniteSets, TLC

CONSTANTS Reqs, Shares, MaxTime, AuthRoot

VARIABLES
    now,
    epoch,
    parentSafe,
    fileIdNow,
    fileVerNow,
    fileNlink,
    fileProtected,
    filePermitted,
    faultParentSwapped,
    faultFileReplaced,
    reqState,
    pinnedRoot,
    ancestorsVerified,
    noFollowOk,
    regularOk,
    nlinkAtCopy,
    idAtCopy,
    idAfterCopy,
    protectedAtCopy,
    listedOk,
    grantRevoked,
    grantExpiry,
    grantEpoch,
    grantBindOk,
    grantActionOk,
    sentChunks,
    sendAuth,
    sendCap,
    sendScope,
    sendBindOk,
    sendActionOk,
    sendTime,
    sendExpiry,
    sendGrantEpoch,
    sendSysEpoch,
    sendRevoked,
    sandboxObs,
    untrustedNet,
    scriptEnabled,
    resp206,
    rStart,
    rEnd,
    rFileLen,
    rLen,
    rEtag,
    rSnapVer,
    lastChunkVer,
    galleryLen,
    galleryIdx,
    gallerySelected,
    galleryCounter,
    zoom,
    viewerPhase,
    uiGen,
    uiItem,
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
    execAutoOpened,
    execExecuted,
    readonlyExported,
    readonlyForSend

vars == <<
    now, epoch, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
    faultParentSwapped, faultFileReplaced,
    reqState, pinnedRoot, ancestorsVerified, noFollowOk, regularOk, nlinkAtCopy,
    idAtCopy, idAfterCopy, protectedAtCopy, listedOk,
    grantRevoked, grantExpiry, grantEpoch, grantBindOk, grantActionOk,
    sentChunks, sendAuth, sendCap, sendScope, sendBindOk, sendActionOk,
    sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
    sandboxObs, untrustedNet, scriptEnabled,
    resp206, rStart, rEnd, rFileLen, rLen, rEtag, rSnapVer, lastChunkVer,
    galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
    viewerPhase, uiGen, uiItem, uiVer, committedGen, committedItem, committedVer, committedPhase,
    activePlayers, clientGrant, viewerTemp,
    shareActive, shareExpiry,
    deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
    execAutoOpened, execExecuted, readonlyExported, readonlyForSend
>>

Init ==
    /\ now = 0
    /\ epoch = 0
    /\ parentSafe = TRUE
    /\ fileIdNow = 1
    /\ fileVerNow = 1
    /\ fileNlink = 1
    /\ fileProtected = FALSE
    /\ filePermitted = TRUE
    /\ faultParentSwapped = FALSE
    /\ faultFileReplaced = FALSE
    /\ reqState = [r \in Reqs |-> "idle"]
    /\ pinnedRoot = [r \in Reqs |-> 0]
    /\ ancestorsVerified = [r \in Reqs |-> FALSE]
    /\ noFollowOk = [r \in Reqs |-> FALSE]
    /\ regularOk = [r \in Reqs |-> FALSE]
    /\ nlinkAtCopy = [r \in Reqs |-> 0]
    /\ idAtCopy = [r \in Reqs |-> 0]
    /\ idAfterCopy = [r \in Reqs |-> 0]
    /\ protectedAtCopy = [r \in Reqs |-> FALSE]
    /\ listedOk = [r \in Reqs |-> FALSE]
    /\ grantRevoked = [r \in Reqs |-> FALSE]
    /\ grantExpiry = [r \in Reqs |-> 1]
    /\ grantEpoch = [r \in Reqs |-> 0]
    /\ grantBindOk = [r \in Reqs |-> TRUE]
    /\ grantActionOk = [r \in Reqs |-> TRUE]
    /\ sentChunks = [r \in Reqs |-> 0]
    /\ sendAuth = [r \in Reqs |-> FALSE]
    /\ sendCap = [r \in Reqs |-> FALSE]
    /\ sendScope = [r \in Reqs |-> FALSE]
    /\ sendBindOk = [r \in Reqs |-> FALSE]
    /\ sendActionOk = [r \in Reqs |-> FALSE]
    /\ sendTime = [r \in Reqs |-> 0]
    /\ sendExpiry = [r \in Reqs |-> 0]
    /\ sendGrantEpoch = [r \in Reqs |-> 0]
    /\ sendSysEpoch = [r \in Reqs |-> 0]
    /\ sendRevoked = [r \in Reqs |-> FALSE]
    /\ sandboxObs = {}
    /\ untrustedNet = {}
    /\ scriptEnabled = FALSE
    /\ resp206 = [r \in Reqs |-> FALSE]
    /\ rStart = [r \in Reqs |-> 0]
    /\ rEnd = [r \in Reqs |-> 0]
    /\ rFileLen = [r \in Reqs |-> 4]
    /\ rLen = [r \in Reqs |-> 0]
    /\ rEtag = [r \in Reqs |-> 0]
    /\ rSnapVer = [r \in Reqs |-> 1]
    /\ lastChunkVer = [r \in Reqs |-> 1]
    /\ galleryLen = 2
    /\ galleryIdx = 0
    /\ gallerySelected = 1
    /\ galleryCounter = 1
    /\ zoom = 1
    /\ viewerPhase = "Closed"
    /\ uiGen = 0
    /\ uiItem = 1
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
    /\ execAutoOpened = FALSE
    /\ execExecuted = FALSE
    /\ readonlyExported = FALSE
    /\ readonlyForSend = FALSE

OpenReq(r) ==
    /\ reqState[r] = "idle"
    /\ filePermitted /\ ~fileProtected
    /\ reqState' = [reqState EXCEPT ![r] = "listed"]
    /\ listedOk' = [listedOk EXCEPT ![r] = TRUE]
    /\ viewerPhase' = IF viewerPhase = "Closed" THEN "Opening" ELSE viewerPhase
    /\ uiGen' = IF viewerPhase = "Closed" THEN uiGen + 1 ELSE uiGen
    /\ clientGrant' = IF viewerPhase = "Closed" THEN 1 ELSE clientGrant
    /\ viewerTemp' = TRUE
    /\ UNCHANGED <<
        now, epoch, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced,
        pinnedRoot, ancestorsVerified, noFollowOk, regularOk, nlinkAtCopy,
        idAtCopy, idAfterCopy, protectedAtCopy,
        grantRevoked, grantExpiry, grantEpoch, grantBindOk, grantActionOk,
        sentChunks, sendAuth, sendCap, sendScope, sendBindOk, sendActionOk,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, untrustedNet, scriptEnabled,
        resp206, rStart, rEnd, rFileLen, rLen, rEtag, rSnapVer, lastChunkVer,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        uiItem, uiVer, committedGen, committedItem, committedVer, committedPhase,
        activePlayers, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        execAutoOpened, execExecuted, readonlyExported, readonlyForSend
        >>

PinAndCopy(r) ==
    /\ reqState[r] = "listed"
    /\ IF parentSafe /\ fileNlink = 1 /\ ~fileProtected
       THEN
           /\ reqState' = [reqState EXCEPT ![r] = "copied"]
           /\ pinnedRoot' = [pinnedRoot EXCEPT ![r] = AuthRoot]
           /\ ancestorsVerified' = [ancestorsVerified EXCEPT ![r] = TRUE]
           /\ noFollowOk' = [noFollowOk EXCEPT ![r] = TRUE]
           /\ regularOk' = [regularOk EXCEPT ![r] = TRUE]
           /\ nlinkAtCopy' = [nlinkAtCopy EXCEPT ![r] = fileNlink]
           /\ idAtCopy' = [idAtCopy EXCEPT ![r] = fileIdNow]
           /\ idAfterCopy' = [idAfterCopy EXCEPT ![r] = fileIdNow]
           /\ protectedAtCopy' = [protectedAtCopy EXCEPT ![r] = fileProtected]
           /\ rSnapVer' = [rSnapVer EXCEPT ![r] = fileVerNow]
           /\ lastChunkVer' = [lastChunkVer EXCEPT ![r] = fileVerNow]
       ELSE
           /\ reqState' = [reqState EXCEPT ![r] = "rejected"]
           /\ UNCHANGED <<pinnedRoot, ancestorsVerified, noFollowOk, regularOk, nlinkAtCopy,
                          idAtCopy, idAfterCopy, protectedAtCopy, rSnapVer, lastChunkVer>>
    /\ UNCHANGED <<
        now, epoch, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantBindOk, grantActionOk,
        sentChunks, sendAuth, sendCap, sendScope, sendBindOk, sendActionOk,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, untrustedNet, scriptEnabled,
        resp206, rStart, rEnd, rFileLen, rLen, rEtag,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiVer, committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        execAutoOpened, execExecuted, readonlyExported, readonlyForSend
        >>

RecheckAndIssue(r) ==
    /\ reqState[r] = "copied"
    /\ IF pinnedRoot[r] = AuthRoot /\ parentSafe /\ fileNlink = 1
          /\ idAtCopy[r] = fileIdNow /\ ~fileProtected /\ now < grantExpiry[r]
          /\ ~grantRevoked[r] /\ grantEpoch[r] = epoch
          /\ viewerPhase /= "Closed"
       THEN
           /\ reqState' = [reqState EXCEPT ![r] = "streaming"]
           /\ idAfterCopy' = [idAfterCopy EXCEPT ![r] = fileIdNow]
           /\ activePlayers' = activePlayers \cup {r}
       ELSE
           /\ reqState' = [reqState EXCEPT ![r] = "rejected"]
           /\ UNCHANGED <<idAfterCopy, activePlayers>>
    /\ UNCHANGED <<
        now, epoch, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced,
        pinnedRoot, ancestorsVerified, noFollowOk, regularOk, nlinkAtCopy,
        idAtCopy, protectedAtCopy, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantBindOk, grantActionOk,
        sentChunks, sendAuth, sendCap, sendScope, sendBindOk, sendActionOk,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, untrustedNet, scriptEnabled,
        resp206, rStart, rEnd, rFileLen, rLen, rEtag, rSnapVer, lastChunkVer,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiVer, committedGen, committedItem, committedVer, committedPhase,
        clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        execAutoOpened, execExecuted, readonlyExported, readonlyForSend
        >>

SendChunk(r) ==
    /\ reqState[r] = "streaming"
    /\ sentChunks[r] = 0
    /\ ~grantRevoked[r]
    /\ grantEpoch[r] = epoch
    /\ now < grantExpiry[r]
    /\ grantBindOk[r]
    /\ grantActionOk[r]
    /\ rSnapVer[r] = fileVerNow
    /\ sentChunks' = [sentChunks EXCEPT ![r] = 1]
    /\ sendAuth' = [sendAuth EXCEPT ![r] = TRUE]
    /\ sendCap' = [sendCap EXCEPT ![r] = TRUE]
    /\ sendScope' = [sendScope EXCEPT ![r] = TRUE]
    /\ sendBindOk' = [sendBindOk EXCEPT ![r] = grantBindOk[r]]
    /\ sendActionOk' = [sendActionOk EXCEPT ![r] = grantActionOk[r]]
    /\ sendTime' = [sendTime EXCEPT ![r] = now]
    /\ sendExpiry' = [sendExpiry EXCEPT ![r] = grantExpiry[r]]
    /\ sendGrantEpoch' = [sendGrantEpoch EXCEPT ![r] = grantEpoch[r]]
    /\ sendSysEpoch' = [sendSysEpoch EXCEPT ![r] = epoch]
    /\ sendRevoked' = [sendRevoked EXCEPT ![r] = grantRevoked[r]]
    /\ resp206' = [resp206 EXCEPT ![r] = TRUE]
    /\ rStart' = [rStart EXCEPT ![r] = 0]
    /\ rEnd' = [rEnd EXCEPT ![r] = 1]
    /\ rLen' = [rLen EXCEPT ![r] = 2]
    /\ rEtag' = [rEtag EXCEPT ![r] = rSnapVer[r]]
    /\ lastChunkVer' = [lastChunkVer EXCEPT ![r] = rSnapVer[r]]
    /\ reqState' = [reqState EXCEPT ![r] = "done"]
    /\ activePlayers' = activePlayers \ {r}
    /\ IF viewerPhase = "Opening" /\ rSnapVer[r] = uiVer
       THEN
           /\ viewerPhase' = "Showing"
           /\ committedGen' = uiGen
           /\ committedItem' = uiItem
           /\ committedVer' = rSnapVer[r]
           /\ committedPhase' = "Opening"
       ELSE
           UNCHANGED <<viewerPhase, committedGen, committedItem, committedVer, committedPhase>>
    /\ UNCHANGED <<
        now, epoch, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced,
        pinnedRoot, ancestorsVerified, noFollowOk, regularOk, nlinkAtCopy,
        idAtCopy, idAfterCopy, protectedAtCopy, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantBindOk, grantActionOk,
        sandboxObs, untrustedNet, scriptEnabled, rFileLen, rSnapVer,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        uiGen, uiItem, uiVer, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        execAutoOpened, execExecuted, readonlyExported, readonlyForSend
        >>

StopRevokedOrExpiredStream(r) ==
    /\ reqState[r] = "streaming"
    /\ (grantRevoked[r] \/ now >= grantExpiry[r] \/ rSnapVer[r] /= fileVerNow \/ viewerPhase = "Closed")
    /\ reqState' = [reqState EXCEPT ![r] = "rejected"]
    /\ activePlayers' = activePlayers \ {r}
    /\ UNCHANGED <<
        now, epoch, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced,
        pinnedRoot, ancestorsVerified, noFollowOk, regularOk, nlinkAtCopy,
        idAtCopy, idAfterCopy, protectedAtCopy, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantBindOk, grantActionOk,
        sentChunks, sendAuth, sendCap, sendScope, sendBindOk, sendActionOk,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, untrustedNet, scriptEnabled,
        resp206, rStart, rEnd, rFileLen, rLen, rEtag, rSnapVer, lastChunkVer,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiVer, committedGen, committedItem, committedVer, committedPhase,
        clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        execAutoOpened, execExecuted, readonlyExported, readonlyForSend
        >>

SwapParent ==
    /\ ~faultParentSwapped
    /\ faultParentSwapped' = TRUE
    /\ parentSafe' = FALSE
    /\ UNCHANGED <<
        now, epoch, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultFileReplaced,
        reqState, pinnedRoot, ancestorsVerified, noFollowOk, regularOk, nlinkAtCopy,
        idAtCopy, idAfterCopy, protectedAtCopy, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantBindOk, grantActionOk,
        sentChunks, sendAuth, sendCap, sendScope, sendBindOk, sendActionOk,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, untrustedNet, scriptEnabled,
        resp206, rStart, rEnd, rFileLen, rLen, rEtag, rSnapVer, lastChunkVer,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiVer, committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        execAutoOpened, execExecuted, readonlyExported, readonlyForSend
        >>

ReplaceFile ==
    /\ ~faultFileReplaced
    /\ faultFileReplaced' = TRUE
    /\ fileIdNow' = 2
    /\ fileVerNow' = 2
    /\ UNCHANGED <<
        now, epoch, parentSafe, fileNlink, fileProtected, filePermitted,
        faultParentSwapped,
        reqState, pinnedRoot, ancestorsVerified, noFollowOk, regularOk, nlinkAtCopy,
        idAtCopy, idAfterCopy, protectedAtCopy, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantBindOk, grantActionOk,
        sentChunks, sendAuth, sendCap, sendScope, sendBindOk, sendActionOk,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, untrustedNet, scriptEnabled,
        resp206, rStart, rEnd, rFileLen, rLen, rEtag, rSnapVer, lastChunkVer,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiVer, committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        execAutoOpened, execExecuted, readonlyExported, readonlyForSend
        >>

RevokeGrant(r) ==
    /\ ~grantRevoked[r]
    /\ reqState[r] \in {"listed", "copied", "streaming"}
    /\ grantRevoked' = [grantRevoked EXCEPT ![r] = TRUE]
    /\ epoch' = epoch + 1
    /\ UNCHANGED <<
        now, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced,
        reqState, pinnedRoot, ancestorsVerified, noFollowOk, regularOk, nlinkAtCopy,
        idAtCopy, idAfterCopy, protectedAtCopy, listedOk,
        grantExpiry, grantEpoch, grantBindOk, grantActionOk,
        sentChunks, sendAuth, sendCap, sendScope, sendBindOk, sendActionOk,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, untrustedNet, scriptEnabled,
        resp206, rStart, rEnd, rFileLen, rLen, rEtag, rSnapVer, lastChunkVer,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiVer, committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        execAutoOpened, execExecuted, readonlyExported, readonlyForSend
        >>

CreateShare(s) ==
    /\ ~shareActive[s]
    /\ viewerPhase = "Showing"
    /\ now < MaxTime
    /\ shareActive' = [shareActive EXCEPT ![s] = TRUE]
    /\ shareExpiry' = [shareExpiry EXCEPT ![s] = now + 1]
    /\ UNCHANGED <<
        now, epoch, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced,
        reqState, pinnedRoot, ancestorsVerified, noFollowOk, regularOk, nlinkAtCopy,
        idAtCopy, idAfterCopy, protectedAtCopy, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantBindOk, grantActionOk,
        sentChunks, sendAuth, sendCap, sendScope, sendBindOk, sendActionOk,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, untrustedNet, scriptEnabled,
        resp206, rStart, rEnd, rFileLen, rLen, rEtag, rSnapVer, lastChunkVer,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiVer, committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        execAutoOpened, execExecuted, readonlyExported, readonlyForSend
        >>

SweepExpiredShare(s) ==
    /\ shareActive[s]
    /\ now >= shareExpiry[s]
    /\ shareActive' = [shareActive EXCEPT ![s] = FALSE]
    /\ UNCHANGED <<
        now, epoch, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced,
        reqState, pinnedRoot, ancestorsVerified, noFollowOk, regularOk, nlinkAtCopy,
        idAtCopy, idAfterCopy, protectedAtCopy, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantBindOk, grantActionOk,
        sentChunks, sendAuth, sendCap, sendScope, sendBindOk, sendActionOk,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, untrustedNet, scriptEnabled,
        resp206, rStart, rEnd, rFileLen, rLen, rEtag, rSnapVer, lastChunkVer,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiVer, committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        execAutoOpened, execExecuted, readonlyExported, readonlyForSend
        >>

CloseViewer ==
    /\ viewerPhase /= "Closed"
    /\ viewerPhase' = "Closed"
    /\ activePlayers' = {}
    /\ clientGrant' = 0
    /\ viewerTemp' = FALSE
    /\ committedGen' = -1
    /\ committedItem' = -1
    /\ committedVer' = -1
    /\ committedPhase' = "Closed"
    /\ reqState' = [r \in Reqs |-> IF reqState[r] \in {"listed", "copied", "streaming"} THEN "rejected" ELSE reqState[r]]
    /\ UNCHANGED <<
        now, epoch, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced,
        pinnedRoot, ancestorsVerified, noFollowOk, regularOk, nlinkAtCopy,
        idAtCopy, idAfterCopy, protectedAtCopy, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantBindOk, grantActionOk,
        sentChunks, sendAuth, sendCap, sendScope, sendBindOk, sendActionOk,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, untrustedNet, scriptEnabled,
        resp206, rStart, rEnd, rFileLen, rLen, rEtag, rSnapVer, lastChunkVer,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        uiGen, uiItem, uiVer, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        execAutoOpened, execExecuted, readonlyExported, readonlyForSend
        >>

AdvanceTime ==
    /\ now < MaxTime
    /\ now' = now + 1
    /\ UNCHANGED <<
        epoch, parentSafe, fileIdNow, fileVerNow, fileNlink, fileProtected, filePermitted,
        faultParentSwapped, faultFileReplaced,
        reqState, pinnedRoot, ancestorsVerified, noFollowOk, regularOk, nlinkAtCopy,
        idAtCopy, idAfterCopy, protectedAtCopy, listedOk,
        grantRevoked, grantExpiry, grantEpoch, grantBindOk, grantActionOk,
        sentChunks, sendAuth, sendCap, sendScope, sendBindOk, sendActionOk,
        sendTime, sendExpiry, sendGrantEpoch, sendSysEpoch, sendRevoked,
        sandboxObs, untrustedNet, scriptEnabled,
        resp206, rStart, rEnd, rFileLen, rLen, rEtag, rSnapVer, lastChunkVer,
        galleryLen, galleryIdx, gallerySelected, galleryCounter, zoom,
        viewerPhase, uiGen, uiItem, uiVer, committedGen, committedItem, committedVer, committedPhase,
        activePlayers, clientGrant, viewerTemp, shareActive, shareExpiry,
        deltaLedger, deltaSessions, deltaDbWrites, deltaSends, deltaModelCalls,
        execAutoOpened, execExecuted, readonlyExported, readonlyForSend
        >>

TerminalIdle ==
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
    \/ \E r \in Reqs : RevokeGrant(r)
    \/ \E r \in Reqs : StopRevokedOrExpiredStream(r)
    \/ \E s \in Shares : CreateShare(s)
    \/ \E s \in Shares : SweepExpiredShare(s)
    \/ SwapParent
    \/ ReplaceFile
    \/ CloseViewer
    \/ AdvanceTime
    \/ TerminalIdle

Spec ==
    Init /\ [][Next]_vars
    /\ WF_vars(AdvanceTime)
    /\ WF_vars(CleanupAction)

F1_PathContainment ==
    \A r \in Reqs :
        /\ (listedOk[r] => (filePermitted /\ ~fileProtected))
        /\ (reqState[r] \in {"streaming", "done"} =>
            (pinnedRoot[r] = AuthRoot
             /\ ancestorsVerified[r]
             /\ noFollowOk[r]
             /\ regularOk[r]
             /\ nlinkAtCopy[r] = 1
             /\ idAtCopy[r] = idAfterCopy[r]
             /\ ~protectedAtCopy[r]))

F2_GrantScope ==
    \A r \in Reqs :
        sentChunks[r] > 0 =>
            (sendAuth[r] /\ sendCap[r] /\ sendScope[r]
             /\ sendBindOk[r] /\ sendActionOk[r]
             /\ sendTime[r] < sendExpiry[r]
             /\ sendGrantEpoch[r] = sendSysEpoch[r]
             /\ ~sendRevoked[r])

F3_SandboxIsolation ==
    sandboxObs = {} /\ untrustedNet = {} /\ ~scriptEnabled

F4_ByteRangeConsistency ==
    \A r \in Reqs :
        resp206[r] =>
            (0 <= rStart[r] /\ rStart[r] <= rEnd[r] /\ rEnd[r] < rFileLen[r]
             /\ rLen[r] = rEnd[r] - rStart[r] + 1
             /\ rEtag[r] = rSnapVer[r]
             /\ lastChunkVer[r] = rSnapVer[r])

F5_GalleryBounds ==
    /\ (galleryLen > 0 =>
        (0 <= galleryIdx /\ galleryIdx < galleryLen
         /\ gallerySelected = galleryIdx + 1
         /\ galleryCounter = galleryIdx + 1
         /\ zoom \in {1, 2, 8}))
    /\ (galleryLen = 0 => (galleryIdx = -1 /\ gallerySelected = 0 /\ galleryCounter = 0))

F6_Lifecycle ==
    /\ (committedGen >= 0 =>
        (committedGen = uiGen /\ committedItem = uiItem /\ committedVer = uiVer /\ viewerPhase /= "Closed"))
    /\ (viewerPhase = "Closed" => (activePlayers = {} /\ clientGrant = 0 /\ ~viewerTemp))

F7_ReadOnlyAndExec ==
    /\ deltaLedger = 0 /\ deltaSessions = 0 /\ deltaDbWrites = 0 /\ deltaSends = 0 /\ deltaModelCalls = 0
    /\ ~execAutoOpened /\ ~execExecuted /\ ~readonlyExported /\ ~readonlyForSend

RevokedStopsStream ==
    \A r \in Reqs : (grantRevoked[r] ~> (reqState[r] /= "streaming"))

ExpiredShareDeleted ==
    \A s \in Shares : ((shareActive[s] /\ now >= shareExpiry[s]) ~> ~shareActive[s])

====
