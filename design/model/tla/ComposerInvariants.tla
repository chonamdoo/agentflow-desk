---- MODULE ComposerInvariants ----
EXTENDS Naturals, Sequences, FiniteSets, TLC

MAX_ATTS == 4
MAX_TEXT == 1
MAX_GEN == 2

CONSTANTS OSValues, Kinds, Owners, Targets

VARIABLES
  atts,
  parts,
  assignedRanks,
  sel,
  nextId,
  drag,
  os,
  focus,
  owner,
  ime,
  locked,
  held,
  levels,
  target,
  current,
  prevCurrent,
  pendingActive,
  pendingTarget,
  pendingGen,
  curGen,
  lastAction,
  lastChipCount,
  lastConsume,
  lastFired,
  lastFocus,
  lastOwner,
  lastIme,
  lastLocked,
  lastEmpty,
  lastRepeat,
  lastHeld,
  lastShiftOnly,
  lastLevelsCard,
  lastCurInLevels,
  lastPendingActive,
  lastUnderMaxGen,
  lastLabel

vars == <<
  atts, parts, assignedRanks, sel, nextId, drag,
  os, focus, owner, ime, locked, held, levels, target, current, prevCurrent,
  pendingActive, pendingTarget, pendingGen, curGen,
  lastAction, lastChipCount, lastConsume, lastFired,
  lastFocus, lastOwner, lastIme, lastLocked, lastEmpty,
  lastRepeat, lastHeld, lastShiftOnly, lastLevelsCard, lastCurInLevels,
  lastPendingActive, lastUnderMaxGen, lastLabel
>>

NumberedAtts(list) ==
  SelectSeq(list, LAMBDA a: a.kind = "I")

NumberedIds(list) ==
  { list[i].id : i \in { j \in 1..Len(list) : list[j].kind = "I" } }

ComputeRanks(list) ==
  LET num == NumberedAtts(list)
  IN [r \in 1..Len(num) |-> [id |-> num[r].id, rank |-> r]]

ChipCount(ps, cid) ==
  Cardinality({ i \in 1..Len(ps) : ps[i].t = "C" /\ ps[i].id = cid })

TotalChipCount(ps) ==
  Cardinality({ i \in 1..Len(ps) : ps[i].t = "C" })

ValidSel(ps, s) ==
  s >= 0 /\ s <= Len(ps)

OsLabel(o) ==
  IF o = "Mac" THEN "shift_up_mac" ELSE "shift_up_win"

EmptyComposer ==
  Len(atts) = 0 /\ Len(parts) = 0 /\ sel = 0

NextLevel(lvl) ==
  IF lvl = 1 THEN 2 ELSE IF lvl = 2 THEN 3 ELSE 1

Init ==
  /\ atts = << >>
  /\ parts = << >>
  /\ assignedRanks = << >>
  /\ sel = 0
  /\ nextId = 1
  /\ drag = FALSE
  /\ os \in OSValues
  /\ focus = "editor"
  /\ owner = "none"
  /\ ime = FALSE
  /\ locked = FALSE
  /\ held = FALSE
  /\ levels = {1, 2, 3}
  /\ target = 0
  /\ current = [t \in Targets |-> 1]
  /\ prevCurrent = [t \in Targets |-> 1]
  /\ pendingActive = FALSE
  /\ pendingTarget = 0
  /\ pendingGen = 0
  /\ curGen = 0
  /\ lastAction = "init"
  /\ lastChipCount = 0
  /\ lastConsume = FALSE
  /\ lastFired = FALSE
  /\ lastFocus = "editor"
  /\ lastOwner = "none"
  /\ lastIme = FALSE
  /\ lastLocked = FALSE
  /\ lastEmpty = TRUE
  /\ lastRepeat = FALSE
  /\ lastHeld = FALSE
  /\ lastShiftOnly = FALSE
  /\ lastLevelsCard = 3
  /\ lastCurInLevels = TRUE
  /\ lastPendingActive = FALSE
  /\ lastUnderMaxGen = TRUE
  /\ lastLabel = OsLabel(os)

DefaultLastVars ==
  /\ lastFocus' = "editor"
  /\ lastOwner' = "none"
  /\ lastIme' = FALSE
  /\ lastLocked' = FALSE
  /\ lastEmpty' = TRUE
  /\ lastRepeat' = FALSE
  /\ lastHeld' = FALSE
  /\ lastShiftOnly' = FALSE
  /\ lastLevelsCard' = 3
  /\ lastCurInLevels' = TRUE
  /\ lastPendingActive' = FALSE
  /\ lastUnderMaxGen' = TRUE
  /\ lastConsume' = FALSE
  /\ lastFired' = FALSE
  /\ prevCurrent' = current

InsertAtt(k) ==
  /\ Len(atts) < MAX_ATTS
  /\ LET a == [id |-> nextId, kind |-> k]
         newAtts == Append(atts, a)
         ins == sel
     IN
       /\ atts' = newAtts
       /\ assignedRanks' = ComputeRanks(newAtts)
       /\ IF k = "I"
          THEN /\ parts' = SubSeq(parts, 1, ins) \o << [t |-> "C", id |-> nextId] >> \o SubSeq(parts, ins + 1, Len(parts))
               /\ sel' = ins + 1
          ELSE /\ parts' = parts
               /\ sel' = sel
       /\ nextId' = nextId + 1
       /\ drag' = FALSE
       /\ lastAction' = "insert"
       /\ lastChipCount' = 0
       /\ DefaultLastVars
       /\ UNCHANGED <<
            os, focus, owner, ime, locked, held, levels, target, current,
            pendingActive, pendingTarget, pendingGen, curGen, lastLabel
          >>

TypeText(isFakeMarker) ==
  /\ Cardinality({ i \in 1..Len(parts) : parts[i].t = "T" }) < MAX_TEXT
  /\ LET ins == sel
     IN
       /\ parts' = SubSeq(parts, 1, ins) \o << [t |-> "T", id |-> 0] >> \o SubSeq(parts, ins + 1, Len(parts))
       /\ sel' = ins + 1
       /\ drag' = FALSE
       /\ lastAction' = IF isFakeMarker THEN "type_fake" ELSE "type_text"
       /\ lastChipCount' = IF isFakeMarker THEN TotalChipCount(parts) ELSE 0
       /\ DefaultLastVars
       /\ UNCHANGED <<
            atts, assignedRanks, nextId,
            os, focus, owner, ime, locked, held, levels, target, current,
            pendingActive, pendingTarget, pendingGen, curGen, lastLabel
          >>

RemoveAt(idx) ==
  /\ idx \in 1..Len(atts)
  /\ LET rem == atts[idx]
         newAtts == SubSeq(atts, 1, idx - 1) \o SubSeq(atts, idx + 1, Len(atts))
         newParts == SelectSeq(parts, LAMBDA p: ~(p.t = "C" /\ p.id = rem.id))
         removedBefore == Cardinality({ i \in 1..Len(parts) : i <= sel /\ parts[i].t = "C" /\ parts[i].id = rem.id })
     IN
       /\ atts' = newAtts
       /\ assignedRanks' = ComputeRanks(newAtts)
       /\ parts' = newParts
       /\ sel' = IF sel >= removedBefore THEN sel - removedBefore ELSE 0
       /\ drag' = FALSE
       /\ lastAction' = "remove"
       /\ lastChipCount' = 0
       /\ DefaultLastVars
       /\ UNCHANGED <<
            nextId, os, focus, owner, ime, locked, held, levels, target, current,
            pendingActive, pendingTarget, pendingGen, curGen, lastLabel
          >>

ToggleIme ==
  /\ ime' = ~ime
  /\ lastAction' = "toggle_ime"
  /\ lastChipCount' = 0
  /\ DefaultLastVars
  /\ UNCHANGED <<
       atts, parts, assignedRanks, sel, nextId, drag,
       os, focus, owner, locked, held, levels, target, current,
       pendingActive, pendingTarget, pendingGen, curGen, lastLabel
     >>

SetOwner(o) ==
  /\ o \in Owners
  /\ owner' = o
  /\ lastAction' = "set_owner"
  /\ lastChipCount' = 0
  /\ DefaultLastVars
  /\ UNCHANGED <<
       atts, parts, assignedRanks, sel, nextId, drag,
       os, focus, ime, locked, held, levels, target, current,
       pendingActive, pendingTarget, pendingGen, curGen, lastLabel
     >>

SwitchTarget ==
  /\ curGen < MAX_GEN
  /\ target' = IF target = 0 THEN 1 ELSE 0
  /\ curGen' = curGen + 1
  /\ lastAction' = "switch_target"
  /\ lastChipCount' = 0
  /\ DefaultLastVars
  /\ UNCHANGED <<
       atts, parts, assignedRanks, sel, nextId, drag,
       os, focus, owner, ime, locked, held, levels, current,
       pendingActive, pendingTarget, pendingGen, lastLabel
     >>

KeyDown(shiftOnly, repeat) ==
  /\ LET canFire ==
           focus = "editor"
           /\ owner = "none"
           /\ ~ime
           /\ ~locked
           /\ EmptyComposer
           /\ ~repeat
           /\ ~held
           /\ shiftOnly
           /\ Cardinality(levels) >= 2
           /\ current[target] \in levels
           /\ ~pendingActive
           /\ curGen < MAX_GEN
     IN
       /\ lastAction' = "keydown"
       /\ lastConsume' = canFire
       /\ lastFired' = canFire
       /\ lastFocus' = focus
       /\ lastOwner' = owner
       /\ lastIme' = ime
       /\ lastLocked' = locked
       /\ lastEmpty' = EmptyComposer
       /\ lastRepeat' = repeat
       /\ lastHeld' = held
       /\ lastShiftOnly' = shiftOnly
       /\ lastLevelsCard' = Cardinality(levels)
       /\ lastCurInLevels' = (current[target] \in levels)
       /\ lastPendingActive' = pendingActive
       /\ lastUnderMaxGen' = (curGen < MAX_GEN)
       /\ lastLabel' = OsLabel(os)
       /\ prevCurrent' = current
       /\ IF canFire
          THEN /\ pendingActive' = TRUE
               /\ pendingTarget' = target
               /\ pendingGen' = curGen + 1
               /\ curGen' = curGen + 1
               /\ held' = TRUE
          ELSE /\ UNCHANGED <<pendingActive, pendingTarget, pendingGen, curGen, held>>
       /\ UNCHANGED <<atts, parts, assignedRanks, sel, nextId, drag, os, focus, owner, ime, locked, levels, target, current, lastChipCount>>

ResolvePending ==
  /\ pendingActive
  /\ LET isStale == (pendingTarget # target) \/ (pendingGen # curGen)
     IN
       /\ prevCurrent' = current
       /\ pendingActive' = FALSE
       /\ IF isStale
          THEN /\ lastAction' = "stale_response"
               /\ UNCHANGED current
          ELSE /\ lastAction' = "fresh_response"
               /\ current' = [current EXCEPT ![pendingTarget] = NextLevel(current[pendingTarget])]
       /\ lastChipCount' = 0
       /\ lastFocus' = "editor"
       /\ lastOwner' = "none"
       /\ lastIme' = FALSE
       /\ lastLocked' = FALSE
       /\ lastEmpty' = TRUE
       /\ lastRepeat' = FALSE
       /\ lastHeld' = FALSE
       /\ lastShiftOnly' = FALSE
       /\ lastLevelsCard' = 3
       /\ lastCurInLevels' = TRUE
       /\ lastPendingActive' = FALSE
       /\ lastUnderMaxGen' = TRUE
       /\ lastConsume' = FALSE
       /\ lastFired' = FALSE
       /\ UNCHANGED <<
            atts, parts, assignedRanks, sel, nextId, drag,
            os, focus, owner, ime, locked, held, levels, target,
            pendingTarget, pendingGen, curGen, lastLabel
          >>

KeyUp ==
  /\ held
  /\ held' = FALSE
  /\ lastAction' = "keyup"
  /\ lastChipCount' = 0
  /\ DefaultLastVars
  /\ UNCHANGED <<
       atts, parts, assignedRanks, sel, nextId, drag,
       os, focus, owner, ime, locked, levels, target, current,
       pendingActive, pendingTarget, pendingGen, curGen, lastLabel
     >>

Next ==
  \/ \E k \in Kinds : InsertAtt(k)
  \/ TypeText(FALSE)
  \/ TypeText(TRUE)
  \/ \E i \in 1..Len(atts) : RemoveAt(i)
  \/ ToggleIme
  \/ \E o \in Owners : SetOwner(o)
  \/ SwitchTarget
  \/ KeyDown(TRUE, FALSE)
  \/ KeyDown(FALSE, FALSE)
  \/ KeyDown(TRUE, TRUE)
  \/ ResolvePending
  \/ KeyUp

Spec == Init /\ [][Next]_vars

InvA1_Cap ==
  Len(atts) <= MAX_ATTS
  /\ Cardinality({ atts[i].id : i \in 1..Len(atts) }) = Len(atts)

InvA2_Bijection ==
  /\ \A i \in 1..Len(atts) :
       ChipCount(parts, atts[i].id) = IF atts[i].kind = "I" THEN 1 ELSE 0
  /\ \A j \in 1..Len(parts) :
       parts[j].t = "C" => parts[j].id \in NumberedIds(atts)

InvA3_ContiguousRanks ==
  LET num == NumberedAtts(atts)
  IN /\ Len(assignedRanks) = Len(num)
     /\ \A r \in 1..Len(num) :
          assignedRanks[r].id = num[r].id /\ assignedRanks[r].rank = r

InvA4_ValidSelection ==
  ValidSel(parts, sel)

InvA5_NoFakeOrOrphanLink ==
  /\ \A j \in 1..Len(parts) :
       parts[j].t = "C" => parts[j].id \in NumberedIds(atts)
  /\ (lastAction = "type_fake") => (TotalChipCount(parts) = lastChipCount)

InvK1_K2_EmptyOnlyGuard ==
  (lastAction = "keydown") =>
    /\ (lastConsume <=> lastFired)
    /\ (lastFired <=> (
          lastFocus = "editor"
          /\ lastOwner = "none"
          /\ ~lastIme
          /\ ~lastLocked
          /\ lastEmpty
          /\ ~lastRepeat
          /\ ~lastHeld
          /\ lastShiftOnly
          /\ lastLevelsCard >= 2
          /\ lastCurInLevels
          /\ ~lastPendingActive
          /\ lastUnderMaxGen
       ))

InvK3_ValidLevel ==
  \A t \in Targets : current[t] \in levels

InvK4_NoStaleTargetMutation ==
  /\ (lastAction = "stale_response") => (current = prevCurrent)
  /\ pendingActive => pendingGen <= curGen

InvK5_OsLabel ==
  lastLabel = OsLabel(os)

IdBound ==
  nextId <= 5

====
