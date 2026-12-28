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
  seg == ".env" || ".env.".toList.isPrefixOf seg.toList || seg == ".git" || seg == ".agent-flow" ||
  seg == ".ssh" || seg == ".aws" || seg == "node_modules"

theorem denied_env : isDeniedSegment ".env" = true := by
  decide

theorem denied_env_local : isDeniedSegment ".env.local" = true := by
  decide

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

inductive InSubtree (realParent : Nat → Option Nat) (isDir : Nat → Bool)
    (isProtected : Nat → Bool) (root : Nat) : Nat → Prop where
  | root : InSubtree realParent isDir isProtected root root
  | step {p c : Nat} :
      InSubtree realParent isDir isProtected root p →
      realParent c = some p →
      isDir p = true →
      isProtected c = false →
      InSubtree realParent isDir isProtected root c

def validChain
    (realParent : Nat → Option Nat) (isDir : Nat → Bool) (isProtected : Nat → Bool) :
    Nat → List LinkStep → Nat → Prop
  | cur, [], finalDir => cur = finalDir
  | cur, step :: rest, finalDir =>
      step.parent = cur ∧
      realParent step.child = some cur ∧
      step.noFollow = true ∧
      step.isDir = true ∧
      isDir cur = true ∧
      step.isProtected = false ∧
      isProtected step.child = false ∧
      validChain realParent isDir isProtected step.child rest finalDir

theorem checkedChainContained
    (realParent : Nat → Option Nat) (isDir : Nat → Bool) (isProtected : Nat → Bool)
    (root cur finalDir : Nat) (steps : List LinkStep)
    (hCur : InSubtree realParent isDir isProtected root cur)
    (hChain : validChain realParent isDir isProtected cur steps finalDir) :
    InSubtree realParent isDir isProtected root finalDir := by
  induction steps generalizing cur with
  | nil =>
      simpa [validChain] using hChain ▸ hCur
  | cons step rest ih =>
      rcases hChain with ⟨hp, hrp, _, _, hdir, _, hprot, hrest⟩
      subst hp
      exact ih step.child (InSubtree.step hCur hrp hdir hprot) hrest

theorem checkedChainFromRootContained
    (realParent : Nat → Option Nat) (isDir : Nat → Bool) (isProtected : Nat → Bool)
    (root finalDir : Nat) (steps : List LinkStep)
    (hChain : validChain realParent isDir isProtected root steps finalDir) :
    InSubtree realParent isDir isProtected root finalDir :=
  checkedChainContained realParent isDir isProtected root root finalDir steps InSubtree.root hChain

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

def initGallery (ids : List Nat) : GalleryState :=
  match ids with
  | [] => { ids := [], index := none }
  | _ :: _ => { ids := ids, index := some 0 }

theorem initGalleryWF (ids : List Nat) : GalleryWF (initGallery ids) := by
  cases ids with
  | nil => simp [initGallery, GalleryWF]
  | cons x xs => simp [initGallery, GalleryWF]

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

inductive GalleryOp where
  | next
  | prev
  | pan (zoom : Nat)
  | remove (pos : Nat)

def applyGalleryOp (s : GalleryState) : GalleryOp → GalleryState
  | .next => moveNext s
  | .prev => movePrev s
  | .pan z => panZoomed s z
  | .remove pos =>
      if pos < s.ids.length then removeItem s pos else s

def runGalleryTrace (s : GalleryState) (ops : List GalleryOp) : GalleryState :=
  ops.foldl applyGalleryOp s

theorem applyGalleryOp_preserves_WF (s : GalleryState) (op : GalleryOp) (h : GalleryWF s) :
    GalleryWF (applyGalleryOp s op) := by
  cases op with
  | next => exact (movePreservesBounds s 1 h).1
  | prev => exact (movePreservesBounds s 1 h).2.1
  | pan z =>
      unfold applyGalleryOp panZoomed
      by_cases hz : z > 1
      · simp [hz, h]
      · simp [hz, (movePreservesBounds s z h).1]
  | remove pos =>
      unfold applyGalleryOp
      by_cases hp : pos < s.ids.length
      · simp [hp, (removePreservesSelection s pos h hp).1]
      · simp [hp, h]

theorem galleryTraceStepWF (s : GalleryState) (ops : List GalleryOp) (h : GalleryWF s) :
    GalleryWF (runGalleryTrace s ops) := by
  induction ops generalizing s with
  | nil => exact h
  | cons op rest ih =>
      exact ih (applyGalleryOp s op) (applyGalleryOp_preserves_WF s op h)

theorem galleryTracePreservesBounds (ids : List Nat) (ops : List GalleryOp) :
    GalleryWF (runGalleryTrace (initGallery ids) ops) :=
  galleryTraceStepWF (initGallery ids) ops (initGalleryWF ids)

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

inductive UiOp where
  | openReq (item version : Nat)
  | switchItem (item version : Nat)
  | close
  | commit (resp : PendingResp)

def initUi : ViewerUI :=
  { phase := ViewerPhase.closed, gen := 0, item := 0, version := 0 }

def applyUiOp (ui : ViewerUI) : UiOp → ViewerUI
  | .openReq item version =>
      if ui.phase == ViewerPhase.closed then
        { phase := ViewerPhase.opening, gen := ui.gen + 1, item := item, version := version }
      else ui
  | .switchItem item version =>
      { phase := ViewerPhase.opening, gen := ui.gen + 1, item := item, version := version }
  | .close =>
      { ui with phase := ViewerPhase.closed, gen := ui.gen + 1 }
  | .commit resp =>
      commitUI ui resp

def runUiTrace (ui : ViewerUI) (ops : List UiOp) : ViewerUI :=
  ops.foldl applyUiOp ui

theorem applyUiOp_gen_mono (ui : ViewerUI) (op : UiOp) :
    ui.gen ≤ (applyUiOp ui op).gen := by
  cases op with
  | openReq item version =>
      unfold applyUiOp
      by_cases hc : ui.phase == ViewerPhase.closed
      · simp [hc]
      · simp [hc]
  | switchItem item version =>
      simp [applyUiOp]
  | close =>
      simp [applyUiOp]
  | commit resp =>
      unfold applyUiOp commitUI
      by_cases hcond :
          (ui.phase != ViewerPhase.closed &&
           resp.gen == ui.gen &&
           resp.item == ui.item &&
           resp.version == ui.version) = true
      · simp [hcond]
      · simp [hcond]

theorem uiTraceGenMonotonic (ui : ViewerUI) (ops : List UiOp) :
    ui.gen ≤ (runUiTrace ui ops).gen := by
  induction ops generalizing ui with
  | nil => exact Nat.le_refl ui.gen
  | cons op rest ih =>
      exact Nat.le_trans (applyUiOp_gen_mono ui op) (ih (applyUiOp ui op))

theorem uiTraceOldGenNeverCommits (pfx sfx : List UiOp) (resp : PendingResp)
    (hOld : resp.gen < (runUiTrace initUi pfx).gen) :
    commitUI (runUiTrace initUi (pfx ++ sfx)) resp = runUiTrace initUi (pfx ++ sfx) := by
  have hAppend : runUiTrace initUi (pfx ++ sfx) = runUiTrace (runUiTrace initUi pfx) sfx := by
    unfold runUiTrace
    exact List.foldl_append
  rw [hAppend]
  have hMono : (runUiTrace initUi pfx).gen ≤ (runUiTrace (runUiTrace initUi pfx) sfx).gen :=
    uiTraceGenMonotonic (runUiTrace initUi pfx) sfx
  have hNe : resp.gen ≠ (runUiTrace (runUiTrace initUi pfx) sfx).gen := by omega
  exact staleNeverCommits (runUiTrace (runUiTrace initUi pfx) sfx) resp (Or.inl hNe)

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

#print axioms grantSound
#print axioms denied_env
#print axioms denied_env_local
#print axioms denyPrefixClosed
#print axioms checkedChainContained
#print axioms checkedChainFromRootContained
#print axioms sliceLength
#print axioms movePreservesBounds
#print axioms removePreservesSelection
#print axioms galleryTracePreservesBounds
#print axioms staleNeverCommits
#print axioms uiTraceGenMonotonic
#print axioms uiTraceOldGenNeverCommits
#print axioms renderProjectionNoninterference

end NaraFileViewer
