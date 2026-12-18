---- MODULE Session ----
EXTENDS Naturals, FiniteSets, TLC

CONSTANTS Bots, Actor, Bystander, NoBot,
          Clicking, Requesting, Perms, EmptyStart, MaxDamage, Finite, Observe, Mutant

VARIABLES ep, out, writes,
          on, perm, cur, old, left,
          st, ver, rej, done, hold,
          sent, told, owed, last

Sessions == {Actor, Bystander}
Cards == Sessions \X Bots
Evolving == {Actor}

server == <<ep, out, writes>>
client == <<st, ver, rej, done, hold>>
ghost  == <<sent, told, owed>>
vars   == <<server, on, perm, cur, old, left, client, ghost, last>>
view   == <<server, on, perm, cur, old, left, client, ghost>>

NoSnap == [ver |-> 0, sub |-> {}, fresh |-> FALSE]
NoCard == <<NoBot, NoBot>>
Max(a, b) == IF a > b THEN a ELSE b
M(name) == Mutant = name

Truth(c, v) == IF v = 2 /\ out[c[1]] = c[2] THEN "closed" ELSE "open"

Can(c) == /\ st[c] = "open"
          /\ ~rej[c]
          /\ ~done[c]
          /\ ~hold[c[1]]
          /\ (perm \/ M("ignorePerm"))

Mark(k, c) == last' = IF Observe THEN [k |-> k, c |-> c] ELSE last

Init ==
  /\ ep = [s \in Sessions |-> 1]
  /\ out = [s \in Sessions |-> NoBot]
  /\ writes = [c \in Cards |-> 0]
  /\ on = TRUE
  /\ perm \in Perms
  /\ cur = [s \in Sessions |-> NoSnap]
  /\ old = [s \in Sessions |-> NoSnap]
  /\ left = MaxDamage
  /\ \E empty \in (IF EmptyStart THEN SUBSET ({Actor} \X Bots) ELSE {{}}) :
       /\ st = [c \in Cards |-> IF c \in empty THEN "none" ELSE "open"]
       /\ ver = [c \in Cards |-> IF c \in empty THEN 0 ELSE 1]
       /\ told = [c \in Cards |-> IF c \in empty \/ ~Observe THEN 0 ELSE 1]
  /\ rej = [c \in Cards |-> FALSE]
  /\ done = [c \in Cards |-> FALSE]
  /\ hold = [s \in Sessions |-> FALSE]
  /\ sent = [c \in Cards |-> FALSE]
  /\ owed = [c \in Cards |-> FALSE]
  /\ last = [k |-> "init", c |-> NoCard]

Advance(s) ==
  /\ s \in Evolving
  /\ ep[s] = 1
  /\ ep' = [ep EXCEPT ![s] = 2]
  /\ \E b \in Bots \cup {NoBot} : out' = [out EXCEPT ![s] = b]
  /\ Mark("advance", NoCard)
  /\ UNCHANGED <<writes, on, perm, cur, old, left, client, ghost>>

Request(s) ==
  /\ s \in Requesting
  /\ on
  /\ cur[s] = NoSnap
  /\ cur' = [cur EXCEPT ![s] =
       [ver |-> ep[s], sub |-> {b \in Bots : writes[<<s, b>>] > 0}, fresh |-> TRUE]]
  /\ Mark("request", <<s, NoBot>>)
  /\ UNCHANGED <<server, on, perm, old, left, client, ghost>>

Accepts(s, r, token) ==
  /\ token \/ M("ignoreToken")
  /\ M("ignoreVersion") \/ \A b \in Bots : r.ver >= ver[<<s, b>>]

Settles(s, r, token) ==
  /\ r.fresh
  /\ \/ token /\ \A b \in Bots : r.ver >= ver[<<s, b>>]
     \/ M("rejectedSettles")

Absorb(s, r, token) ==
  /\ owed' = IF Observe /\ Settles(s, r, token) THEN [c \in Cards |-> IF c[1] = s THEN FALSE ELSE owed[c]] ELSE owed
  /\ told' = IF Observe /\ token THEN [c \in Cards |-> IF c[1] = s THEN Max(told[c], r.ver) ELSE told[c]] ELSE told
  /\ IF Accepts(s, r, token)
     THEN /\ st' = [c \in Cards |-> IF c[1] = s THEN Truth(c, r.ver) ELSE st[c]]
          /\ ver' = [c \in Cards |-> IF c[1] = s THEN r.ver ELSE ver[c]]
          /\ rej' = [c \in Cards |-> IF c[1] = s /\ ~M("neverRelease") THEN FALSE ELSE rej[c]]
          /\ done' = [c \in Cards |-> IF c[1] = s
                        THEN (IF M("trustSnapshotSubmitted") THEN FALSE ELSE done[c]) \/ c[2] \in r.sub
                        ELSE done[c]]
          /\ hold' = [x \in Sessions |->
                        IF (x = s \/ M("crossRelease")) /\ ~M("neverRelease") THEN FALSE ELSE hold[x]]
     ELSE UNCHANGED client
  /\ Mark("resp", <<s, NoBot>>)

DeliverCur(s) ==
  /\ on
  /\ cur[s] # NoSnap
  /\ Absorb(s, cur[s], TRUE)
  /\ cur' = [cur EXCEPT ![s] = NoSnap]
  /\ \E keep \in {old[s], cur[s]} : old' = [old EXCEPT ![s] = keep]
  /\ UNCHANGED <<server, on, perm, left, sent>>

DeliverOld(s) ==
  /\ on
  /\ old[s] # NoSnap
  /\ Absorb(s, old[s], FALSE)
  /\ UNCHANGED <<server, on, perm, left, cur, old, sent>>

Retire(S, stale) ==
  \E keepOld \in SUBSET {s \in S : cur[s] # NoSnap /\ old[s] # NoSnap} :
    LET Age(r) == IF stale /\ r # NoSnap THEN [r EXCEPT !.fresh = FALSE] ELSE r
    IN /\ old' = [s \in Sessions |->
                    IF s \notin S THEN old[s]
                    ELSE IF cur[s] = NoSnap \/ s \in keepOld THEN Age(old[s]) ELSE Age(cur[s])]
       /\ cur' = [s \in Sessions |-> IF s \in S THEN NoSnap ELSE cur[s]]

Told(c, v) == told' = IF Observe THEN [told EXCEPT ![c] = Max(@, v)] ELSE told

LiveFull(c, v) ==
  /\ on
  /\ c[1] \in Evolving
  /\ v \in 1..ep[c[1]]
  /\ Told(c, v)
  /\ IF v >= ver[c]
     THEN /\ st' = [st EXCEPT ![c] = Truth(c, v)]
          /\ ver' = [ver EXCEPT ![c] = v]
     ELSE UNCHANGED <<st, ver>>
  /\ IF M("autoSubmit") /\ Can(c)
     THEN /\ sent' = [sent EXCEPT ![c] = TRUE]
          /\ done' = [done EXCEPT ![c] = TRUE]
     ELSE UNCHANGED <<sent, done>>
  /\ Mark("full", c)
  /\ UNCHANGED <<server, on, perm, cur, old, left, rej, hold, owed>>

LivePartial(c, v) ==
  /\ on
  /\ c[1] \in Evolving
  /\ v \in 1..ep[c[1]]
  /\ Truth(c, v) = "open"
  /\ Told(c, v)
  /\ ver' = [ver EXCEPT ![c] = Max(@, v)]
  /\ IF M("partialRelease")
     THEN /\ hold' = [hold EXCEPT ![c[1]] = FALSE]
          /\ rej' = [rej EXCEPT ![c] = FALSE]
     ELSE UNCHANGED <<hold, rej>>
  /\ Mark("partial", c)
  /\ UNCHANGED <<server, on, perm, cur, old, left, st, done, sent, owed>>

Spend == /\ left > 0
         /\ left' = IF Finite THEN left - 1 ELSE left

DamagedDefinite(c, v) ==
  /\ on
  /\ c[1] \in Evolving
  /\ v \in 1..ep[c[1]]
  /\ Spend
  /\ Told(c, v)
  /\ owed' = IF Observe THEN [owed EXCEPT ![c] = TRUE] ELSE owed
  /\ Retire({c[1]}, TRUE)
  /\ rej' = IF M("forgetOnEmpty") /\ st[c] = "none" THEN rej ELSE [rej EXCEPT ![c] = TRUE]
  /\ hold' = IF M("holdOnDefinite") THEN [hold EXCEPT ![c[1]] = TRUE] ELSE hold
  /\ Mark("dmg", c)
  /\ UNCHANGED <<server, on, perm, st, ver, done, sent>>

Ambiguous(c, v) ==
  /\ on
  /\ c[1] \in Evolving
  /\ v \in 1..ep[c[1]]
  /\ Spend
  /\ Told(c, v)
  /\ owed' = [d \in Cards |-> IF Observe /\ d[1] = c[1] THEN TRUE ELSE owed[d]]
  /\ Retire({c[1]}, TRUE)
  /\ IF M("guessOwner")
     THEN /\ \E g \in Bots : rej' = [rej EXCEPT ![<<c[1], g>>] = TRUE]
          /\ UNCHANGED hold
     ELSE /\ hold' = [s \in Sessions |->
                        IF s = c[1] \/ M("holdAllSessions") THEN TRUE ELSE hold[s]]
          /\ UNCHANGED rej
  /\ IF M("closeOnAmbiguous")
     THEN \E g \in Bots : st' = [st EXCEPT ![<<c[1], g>>] = "closed"]
     ELSE UNCHANGED st
  /\ Mark("amb", c)
  /\ UNCHANGED <<server, on, perm, ver, done, sent>>

Disconnect ==
  /\ on
  /\ on' = FALSE
  /\ Retire(Sessions, FALSE)
  /\ hold' = IF M("offlineRelease") THEN [s \in Sessions |-> FALSE] ELSE hold
  /\ Mark("disconnect", NoCard)
  /\ UNCHANGED <<server, perm, left, st, ver, rej, done, ghost>>

Reconnect ==
  /\ ~on
  /\ on' = TRUE
  /\ Mark("reconnect", NoCard)
  /\ UNCHANGED <<server, perm, cur, old, left, client, ghost>>

Restart ==
  /\ Retire(Sessions, FALSE)
  /\ IF M("restoreLosesHold")
     THEN /\ hold' = [s \in Sessions |-> FALSE]
          /\ rej' = [c \in Cards |-> FALSE]
     ELSE UNCHANGED <<hold, rej>>
  /\ done' = IF M("restoreLosesSubmitted") THEN [c \in Cards |-> FALSE] ELSE done
  /\ Mark("restart", NoCard)
  /\ UNCHANGED <<server, on, perm, left, st, ver, ghost>>

Tap(c) ==
  /\ c[1] \in Clicking
  /\ Can(c)
  /\ done' = [done EXCEPT ![c] = TRUE]
  /\ sent' = [sent EXCEPT ![c] = TRUE]
  /\ Mark("tap", c)
  /\ UNCHANGED <<server, on, perm, cur, old, left, st, ver, rej, hold, told, owed>>

Receive(c) ==
  /\ on
  /\ sent[c]
  /\ perm \/ M("ignorePerm")
  /\ Truth(c, ep[c[1]]) = "open"
  /\ writes[c] = 0 \/ (M("noServerDedup") /\ writes[c] < 2)
  /\ writes' = [writes EXCEPT ![c] = @ + 1]
  /\ Mark("receive", c)
  /\ UNCHANGED <<ep, out, on, perm, cur, old, left, client, ghost>>

Next ==
  \/ \E s \in Sessions : Advance(s) \/ Request(s) \/ DeliverCur(s) \/ DeliverOld(s)
  \/ \E c \in Cards, v \in 1..2 :
       LiveFull(c, v) \/ LivePartial(c, v) \/ DamagedDefinite(c, v) \/ Ambiguous(c, v)
  \/ \E c \in Cards : Tap(c) \/ Receive(c)
  \/ Disconnect \/ Reconnect \/ Restart

Spec == Init /\ [][Next]_vars

Delivery == \A s \in Requesting : SF_vars(Request(s)) /\ SF_vars(DeliverCur(s))
FairSpec == Spec /\ Delivery /\ WF_vars(Reconnect)
OfflineForeverSpec == Spec /\ Delivery

DamageThenRequest ==
  \/ last.k = "init" /\ \E c \in Cards : DamagedDefinite(c, 1) \/ Ambiguous(c, 1)
  \/ last.k \in {"dmg", "amb"} /\ Request(Actor)
LateDelivery ==
  \/ DamageThenRequest
  \/ last.k = "request" /\ Disconnect
  \/ last.k = "disconnect" /\ Reconnect
  \/ last.k = "reconnect" /\ DeliverOld(Actor)
OlderDelivery ==
  \/ DamageThenRequest
  \/ last.k = "request" /\ Advance(Actor)
  \/ last.k = "advance" /\ \E c \in Cards : LiveFull(c, 2)
  \/ last.k = "full" /\ DeliverCur(Actor)
LateDeliverySpec == Init /\ [][LateDelivery]_vars
OlderDeliverySpec == Init /\ [][OlderDelivery]_vars

TypeOK ==
  /\ st \in [Cards -> {"none", "open", "closed"}]
  /\ ver \in [Cards -> 0..2]
  /\ told \in [Cards -> 0..2]
  /\ writes \in [Cards -> 0..2]

NoStaleReopen == \A c \in Cards : Can(c) => ver[c] >= told[c]
BlockedUntilFreshFull == \A c \in Cards : owed[c] => ~Can(c)
NoReopenSubmitted == \A c \in Cards : sent[c] => ~Can(c)
NoDuplicateWrite == \A c \in Cards : writes[c] <= 1
NoReadOnlySend == \A c \in Cards : sent[c] => perm
ScreenMatchesServer == \A c \in Cards : st[c] # "none" => st[c] = Truth(c, ver[c])

DamageKeepsScreen ==
  [][last'.k \in {"amb", "dmg"} => (st' = st /\ ver' = ver)]_vars

OnlyTargetChanges ==
  [][ /\ last'.k \in {"full", "partial", "dmg"} =>
           \A c \in Cards \ {last'.c} :
             st'[c] = st[c] /\ ver'[c] = ver[c] /\ Can(c)' = Can(c)
      /\ last'.k \in {"amb", "resp"} =>
           \A c \in Cards : c[1] # last'.c[1] =>
             st'[c] = st[c] /\ ver'[c] = ver[c] /\ Can(c)' = Can(c) ]_vars

NoNeedlessBlock ==
  [][\A c \in Cards : Can(c) /\ ~Can(c)' =>
        owed'[c] \/ sent'[c] \/ Truth(c, told[c])' = "closed"]_vars

OnlyTapSends == [][sent' # sent => last'.k = "tap"]_vars

OwedUntilAccepted ==
  [][\A c \in Cards : owed[c] /\ ~owed'[c] =>
        /\ last'.k = "resp"
        /\ cur[c[1]] # NoSnap
        /\ cur'[c[1]] = NoSnap
        /\ \A b \in Bots : cur[c[1]].ver >= ver[<<c[1], b>>]]_vars

RejectedKeepsOwed ==
  [][last'.k = "resp" =>
        (\E c \in Cards : owed[c]) /\ owed' = owed /\ client' = client]_vars

Recovers ==
  \A c \in Cards :
    []<>(Can(c) \/ sent[c] \/ ~perm \/ Truth(c, ep[c[1]]) = "closed")

NeverReleased == [][\A s \in Sessions : hold[s] => hold'[s]]_vars
NextTapOnlyAfterAmbiguous ==
  Next /\ last'.k # "dmg" /\ (last'.k = "tap" => left = 0)
AfterAmbiguousSpec == Init /\ [][NextTapOnlyAfterAmbiguous]_vars
NeverWrittenAfterRecovery == \A c \in Cards : writes[c] = 0
NeverIndependentOffline ==
  ~(~on /\ hold[Actor] /\ \E b \in Bots : Can(<<Bystander, b>>))

Symmetry == Permutations(Bots)
====
