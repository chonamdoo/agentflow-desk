namespace NaraFileViewer

inductive Action where
  | read
  | export
  | forSend
  deriving DecidableEq, Repr

structure Binding where
  principal : Nat
  project : Nat
  item : Nat
  version : Nat
  deriving DecidableEq, Repr

structure Request where
  binding : Binding
  action : Action
  deriving DecidableEq, Repr

structure Grant where
  binding : Binding
  allowed : List Action
  expiry : Nat
  epoch : Nat

def grantCheck (g : Grant) (r : Request) (now epoch : Nat)
    (revoked auth cap scope : Bool) : Bool :=
  auth && cap && scope && (g.binding == r.binding) &&
  (g.allowed.contains r.action) && (now < g.expiry) &&
  (g.epoch == epoch) && (!revoked)

theorem grantSound
    (g : Grant) (r : Request) (now epoch : Nat)
    (revoked auth cap scope : Bool)
    (h : grantCheck g r now epoch revoked auth cap scope = true) :
    auth = true ∧ cap = true ∧ scope = true ∧
    g.binding = r.binding ∧ r.action ∈ g.allowed ∧
    now < g.expiry ∧ g.epoch = epoch ∧ revoked = false := by
  unfold grantCheck at h
  simp [Bool.and_eq_true, decide_eq_true_eq, List.contains_eq_mem] at h
  rcases h with ⟨⟨⟨⟨⟨⟨⟨ha, hc⟩, hs⟩, hb⟩, hal⟩, ht⟩, he⟩, hr⟩
  exact ⟨ha, hc, hs, hb, hal, ht, he, hr⟩

def isDeniedSegment (seg : String) : Bool :=
  seg == ".env" || seg == ".git" || seg == ".agent-flow" ||
  seg == ".ssh" || seg == ".aws" || seg == "node_modules"

def hasDeniedPrefix (path : List String) : Bool :=
  path.any isDeniedSegment

theorem denyPrefixClosed (pfx sfx : List String)
    (h : hasDeniedPrefix pfx = true) :
    hasDeniedPrefix (pfx ++ sfx) = true := by
  unfold hasDeniedPrefix at h ⊢
  rw [List.any_append]
  simp [h]

structure LinkStep where
  parent : Nat
  child : Nat
  noFollow : Bool
  isDir : Bool
  isProtected : Bool

def validChain (inside : Nat → Prop) : Nat → List LinkStep → Nat → Prop
  | cur, [], finalDir => cur = finalDir
  | cur, step :: rest, finalDir =>
      step.parent = cur ∧
      step.noFollow = true ∧
      step.isDir = true ∧
      step.isProtected = false ∧
      (inside cur → inside step.child) ∧
      validChain inside step.child rest finalDir

theorem checkedChainContained
    (inside : Nat → Prop) (root finalDir : Nat) (steps : List LinkStep)
    (hRoot : inside root)
    (hChain : validChain inside root steps finalDir) :
    inside finalDir := by
  induction steps generalizing root with
  | nil =>
      simpa [validChain] using hChain ▸ hRoot
  | cons step rest ih =>
      rcases hChain with ⟨_, _, _, _, hStep, hRest⟩
      exact ih step.child (hStep hRoot) hRest

def byteSlice (buf : List UInt8) (s e : Nat) : List UInt8 :=
  (buf.drop s).take (e - s + 1)

theorem sliceLength (buf : List UInt8) (s e : Nat)
    (hse : s ≤ e) (he : e < buf.length) :
    (byteSlice buf s e).length = e - s + 1 := by
  unfold byteSlice
  rw [List.length_take, List.length_drop]
  omega

structure GalleryState where
  ids : List Nat
  index : Option Nat

def GalleryWF (s : GalleryState) : Prop :=
  match s.ids with
  | [] => s.index = none
  | _ :: _ => ∃ i, s.index = some i ∧ i < s.ids.length

def moveNext (s : GalleryState) : GalleryState :=
  match s.ids, s.index with
  | [], _ => { s with index := none }
  | ids, some i =>
      if i + 1 < ids.length then { s with index := some (i + 1) } else s
  | _ :: _, none => { s with index := some 0 }

def movePrev (s : GalleryState) : GalleryState :=
  match s.ids, s.index with
  | [], _ => { s with index := none }
  | _, some i =>
      if i > 0 then { s with index := some (i - 1) } else s
  | _ :: _, none => { s with index := some 0 }

def panZoomed (s : GalleryState) (zoom : Nat) : GalleryState :=
  if zoom > 1 then s else moveNext s

theorem movePreservesBounds (s : GalleryState) (zoom : Nat) (h : GalleryWF s) :
    GalleryWF (moveNext s) ∧ GalleryWF (movePrev s) ∧
    (zoom > 1 → (panZoomed s zoom).index = s.index) := by
  cases s with
  | mk ids idx =>
    refine ⟨?_, ?_, ?_⟩
    · cases ids with
      | nil => simp [moveNext, GalleryWF]
      | cons x xs =>
          cases idx with
          | none => simp [moveNext, GalleryWF]
          | some i =>
              simp only [GalleryWF] at h
              rcases h with ⟨j, hj, hlt⟩
              cases hj
              simp only [moveNext]
              simp only [List.length_cons] at hlt
              by_cases hnext : i < xs.length
              · simp [hnext, GalleryWF]
              · simp [hnext, GalleryWF, hlt]
    · cases ids with
      | nil => simp [movePrev, GalleryWF]
      | cons x xs =>
          cases idx with
          | none => simp [movePrev, GalleryWF]
          | some i =>
              simp only [GalleryWF] at h
              rcases h with ⟨j, hj, hlt⟩
              cases hj
              simp only [movePrev]
              simp only [List.length_cons] at hlt
              by_cases hpos : i > 0
              · simp only [hpos, ite_true, GalleryWF]
                exact ⟨i - 1, rfl, by simp only [List.length_cons]; omega⟩
              · simp [hpos, GalleryWF, hlt]
    · intro hz
      simp [panZoomed, hz]

def removeAt (xs : List Nat) (pos : Nat) : List Nat :=
  xs.take pos ++ xs.drop (pos + 1)

theorem removeAt_length (xs : List Nat) (pos : Nat) (h : pos < xs.length) :
    (removeAt xs pos).length = xs.length - 1 := by
  unfold removeAt
  rw [List.length_append, List.length_take, List.length_drop]
  omega

def removeItem (s : GalleryState) (pos : Nat) : GalleryState :=
  let nextIds := removeAt s.ids pos
  match nextIds, s.index with
  | [], _ => { ids := [], index := none }
  | _ :: _, none => { ids := nextIds, index := some 0 }
  | _ :: _, some i =>
      let ni :=
        if pos < i then i - 1
        else if i < nextIds.length then i
        else nextIds.length - 1
      { ids := nextIds, index := some ni }

def selectedId (s : GalleryState) : Option Nat :=
  s.index.bind (fun i => s.ids[i]?)

theorem removeAt_get_lt (xs : List Nat) (pos i : Nat) (hpos : pos < xs.length) (h : i < pos) :
    (removeAt xs pos)[i]? = xs[i]? := by
  unfold removeAt
  rw [List.getElem?_append_left (by simp only [List.length_take]; omega)]
  rw [List.getElem?_take_of_lt h]

theorem removeAt_get_ge (xs : List Nat) (pos i : Nat) (hpos : pos < xs.length) (h : pos < i) :
    (removeAt xs pos)[i - 1]? = xs[i]? := by
  unfold removeAt
  have htake : (xs.take pos).length = pos := by
    rw [List.length_take]
    omega
  rw [List.getElem?_append_right (by omega)]
  rw [htake, List.getElem?_drop]
  congr 1
  omega

theorem removePreservesSelection (s : GalleryState) (pos : Nat)
    (h : GalleryWF s) (hpos : pos < s.ids.length) :
    GalleryWF (removeItem s pos) ∧
    (∀ i, s.index = some i → i ≠ pos → selectedId (removeItem s pos) = selectedId s) := by
  constructor
  · unfold removeItem
    dsimp only
    cases hlist : removeAt s.ids pos with
    | nil => simp [GalleryWF]
    | cons y ys =>
        cases hidx : s.index with
        | none => simp [GalleryWF]
        | some i =>
            have hlen : (removeAt s.ids pos).length = s.ids.length - 1 :=
              removeAt_length s.ids pos hpos
            rw [hlist] at hlen
            cases hids : s.ids with
            | nil =>
                simp [hids] at hpos
            | cons x xs =>
                simp only [GalleryWF, hids, hidx] at h
                rcases h with ⟨j, hj, hlt⟩
                cases hj
                simp only [GalleryWF]
                refine ⟨_, rfl, ?_⟩
                simp only [hids, List.length_cons] at hlen hlt
                by_cases hpi : pos < i
                · simp [hpi]
                  omega
                · by_cases hilt : i < ys.length + 1
                  · simp [hpi, hilt]
                  · simp [hpi, hilt]
  · intro i hidx hne
    have hi_lt : i < s.ids.length := by
      cases hids : s.ids with
      | nil => simp [hids] at hpos
      | cons x xs =>
          simp only [GalleryWF, hids, hidx] at h
          rcases h with ⟨j, hj, hlt⟩
          cases hj
          simpa [hids] using hlt
    have hlen : (removeAt s.ids pos).length = s.ids.length - 1 :=
      removeAt_length s.ids pos hpos
    unfold removeItem selectedId
    dsimp only
    cases hlist : removeAt s.ids pos with
    | nil =>
        rw [hlist] at hlen
        simp only [List.length_nil] at hlen
        omega
    | cons y ys =>
        rw [hidx]
        rw [hlist] at hlen
        simp only [Option.bind_some]
        by_cases hpi : pos < i
        · simp only [hpi, ite_true]
          rw [← hlist]
          exact removeAt_get_ge s.ids pos i hpos hpi
        · have hip : i < pos := by omega
          have hi_next : i < (y :: ys).length := by
            simp only [List.length_cons] at hlen ⊢
            omega
          simp only [hpi, ite_false, hi_next, ite_true]
          rw [← hlist]
          exact removeAt_get_lt s.ids pos i hpos hip

inductive ViewerPhase where
  | closed
  | opening
  | showing
  deriving DecidableEq, Repr

structure ViewerUI where
  phase : ViewerPhase
  gen : Nat
  item : Nat
  version : Nat
  deriving DecidableEq, Repr

structure PendingResp where
  gen : Nat
  item : Nat
  version : Nat
  deriving DecidableEq, Repr

def commitUI (ui : ViewerUI) (resp : PendingResp) : ViewerUI :=
  if ui.phase != ViewerPhase.closed &&
     resp.gen == ui.gen &&
     resp.item == ui.item &&
     resp.version == ui.version
  then { ui with phase := ViewerPhase.showing }
  else ui

theorem staleNeverCommits (ui : ViewerUI) (resp : PendingResp)
    (hStale : resp.gen ≠ ui.gen ∨ resp.item ≠ ui.item ∨ resp.version ≠ ui.version ∨ ui.phase = ViewerPhase.closed) :
    commitUI ui resp = ui := by
  unfold commitUI
  rcases hStale with hg | hi | hv | hp
  · simp [hg]
  · simp [hi]
  · simp [hv]
  · simp [hp]

structure Secrets where
  install : Nat
  bearer : Nat
  cookie : Nat
  grant : Nat

structure PublicInput where
  docId : Nat
  viewMode : Nat
  allowed : Bool

structure FullState where
  pub : PublicInput
  sec : Secrets

structure RenderedObs where
  docId : Option Nat
  viewMode : Nat
  scriptEnabled : Bool
  networkHosts : List String
  deriving DecidableEq, Repr

def renderProject (st : FullState) : RenderedObs :=
  if st.pub.allowed then
    { docId := some st.pub.docId
      viewMode := st.pub.viewMode
      scriptEnabled := false
      networkHosts := [] }
  else
    { docId := none
      viewMode := st.pub.viewMode
      scriptEnabled := false
      networkHosts := [] }

def renderTrace (inputs : List PublicInput) (sec : Secrets) : List RenderedObs :=
  inputs.map (fun p => renderProject ⟨p, sec⟩)

theorem renderProjectionNoninterference
    (inputs : List PublicInput) (s1 s2 : Secrets) :
    renderTrace inputs s1 = renderTrace inputs s2 := by
  induction inputs with
  | nil => rfl
  | cons p rest ih =>
      simp only [renderTrace, List.map_cons]
      have hstep : renderProject ⟨p, s1⟩ = renderProject ⟨p, s2⟩ := by
        unfold renderProject
        cases p.allowed <;> rfl
      have hrest : rest.map (fun q => renderProject ⟨q, s1⟩) = rest.map (fun q => renderProject ⟨q, s2⟩) := ih
      rw [hstep]
      exact congrArg (List.cons (renderProject ⟨p, s2⟩)) hrest

end NaraFileViewer
