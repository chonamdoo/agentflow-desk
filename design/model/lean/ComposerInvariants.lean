namespace ComposerInvariants

inductive Kind where
  | img
  | file
  | conv
deriving DecidableEq, Repr

structure Att where
  id : Nat
  kind : Kind
deriving DecidableEq, Repr

inductive Part where
  | text
  | chip (id : Nat)
deriving DecidableEq, Repr

def isNumbered (k : Kind) : Bool :=
  k == Kind.img

def numberedIds : List Att → List Nat
  | [] => []
  | a :: rest => if isNumbered a.kind then a.id :: numberedIds rest else numberedIds rest

def assignRanksFrom (next : Nat) : List Att → List (Nat × Nat)
  | [] => []
  | a :: rest =>
    if isNumbered a.kind then
      (a.id, next) :: assignRanksFrom (next + 1) rest
    else
      assignRanksFrom next rest

def assignRanks (atts : List Att) : List (Nat × Nat) :=
  assignRanksFrom 1 atts

def countChip (id : Nat) : List Part → Nat
  | [] => 0
  | Part.text :: rest => countChip id rest
  | Part.chip cid :: rest => (if cid == id then 1 else 0) + countChip id rest

def insertChipAt (cid : Nat) : Nat → List Part → List Part
  | 0, ps => Part.chip cid :: ps
  | _ + 1, [] => [Part.chip cid]
  | n + 1, p :: ps => p :: insertChipAt cid n ps

def removeChip (cid : Nat) : List Part → List Part
  | [] => []
  | Part.text :: rest => Part.text :: removeChip cid rest
  | Part.chip x :: rest => if x == cid then removeChip cid rest else Part.chip x :: removeChip cid rest

def removeAtt (cid : Nat) : List Att → List Att
  | [] => []
  | a :: rest => if a.id == cid then removeAtt cid rest else a :: removeAtt cid rest

def chipIds : List Part → List Nat
  | [] => []
  | Part.text :: rest => chipIds rest
  | Part.chip cid :: rest => cid :: chipIds rest

def Bijection (atts : List Att) (parts : List Part) : Prop :=
  (numberedIds atts).Nodup
  ∧ (chipIds parts).Nodup
  ∧ (∀ a ∈ atts, countChip a.id parts = if isNumbered a.kind then 1 else 0)
  ∧ (∀ id, countChip id parts > 0 → id ∈ numberedIds atts)

theorem duplicate_image_ids_not_bijection :
    ¬ Bijection [{ id := 1, kind := Kind.img }, { id := 1, kind := Kind.img }] [Part.chip 1] := by
  intro h
  have hnd : ([1, 1] : List Nat).Nodup := h.1
  simp at hnd

theorem countChip_insert_same (cid : Nat) (k : Nat) (ps : List Part) :
    countChip cid (insertChipAt cid k ps) = countChip cid ps + 1 := by
  induction k generalizing ps with
  | zero =>
    simp [insertChipAt, countChip, Nat.add_comm]
  | succ k ih =>
    cases ps with
    | nil =>
      simp [insertChipAt, countChip]
    | cons p ps =>
      cases p with
      | text =>
        simp [insertChipAt, countChip, ih]
      | chip x =>
        simp [insertChipAt, countChip, ih]
        omega

theorem countChip_insert_other (cid other : Nat) (k : Nat) (ps : List Part) (hne : other ≠ cid) :
    countChip other (insertChipAt cid k ps) = countChip other ps := by
  induction k generalizing ps with
  | zero =>
    have hbeq : (cid == other) = false := beq_false_of_ne (Ne.symm hne)
    simp [insertChipAt, countChip, hbeq]
  | succ k ih =>
    cases ps with
    | nil =>
      have hbeq : (cid == other) = false := beq_false_of_ne (Ne.symm hne)
      simp [insertChipAt, countChip, hbeq]
    | cons p ps =>
      cases p with
      | text =>
        simp [insertChipAt, countChip, ih]
      | chip x =>
        simp [insertChipAt, countChip, ih]

theorem countChip_remove_same (cid : Nat) (ps : List Part) :
    countChip cid (removeChip cid ps) = 0 := by
  induction ps with
  | nil => simp [removeChip, countChip]
  | cons p ps ih =>
    cases p with
    | text => simp [removeChip, countChip, ih]
    | chip x =>
      by_cases h : x = cid
      · subst h
        simp [removeChip, ih]
      · have hbeq : (x == cid) = false := beq_false_of_ne h
        simp [removeChip, countChip, hbeq, ih]

theorem countChip_remove_other (cid other : Nat) (ps : List Part) (hne : other ≠ cid) :
    countChip other (removeChip cid ps) = countChip other ps := by
  induction ps with
  | nil => simp [removeChip, countChip]
  | cons p ps ih =>
    cases p with
    | text => simp [removeChip, countChip, ih]
    | chip x =>
      by_cases h : x = cid
      · subst h
        have hbeq : (x == other) = false := beq_false_of_ne (Ne.symm hne)
        simp [removeChip, countChip, hbeq, ih]
      · have hbeq : (x == cid) = false := beq_false_of_ne h
        simp [removeChip, countChip, hbeq, ih]

theorem mem_numberedIds_implies_exists_att (atts : List Att) (id : Nat)
    (h : id ∈ numberedIds atts) :
    ∃ a ∈ atts, a.id = id ∧ isNumbered a.kind = true := by
  induction atts with
  | nil => simp [numberedIds] at h
  | cons a rest ih =>
    unfold numberedIds at h
    split at h
    · next hnum =>
      simp only [List.mem_cons] at h
      cases h with
      | inl heq =>
        exact ⟨a, List.Mem.head _, heq.symm, hnum⟩
      | inr htail =>
        obtain ⟨b, hb, hbid, hbnum⟩ := ih htail
        exact ⟨b, List.Mem.tail _ hb, hbid, hbnum⟩
    · obtain ⟨b, hb, hbid, hbnum⟩ := ih h
      exact ⟨b, List.Mem.tail _ hb, hbid, hbnum⟩

theorem mem_numberedIds_removeAtt_of_ne (atts : List Att) (rem id : Nat)
    (hne : id ≠ rem) (h : id ∈ numberedIds atts) :
    id ∈ numberedIds (removeAtt rem atts) := by
  induction atts with
  | nil => simp [numberedIds] at h
  | cons a rest ih =>
    unfold numberedIds at h
    unfold removeAtt
    by_cases heq : a.id = rem
    · have hbeq : (a.id == rem) = true := beq_iff_eq.mpr heq
      rw [ite_eq_left hbeq]
      split at h
      · simp only [List.mem_cons] at h
        cases h with
        | inl hhead =>
          exfalso
          exact hne (hhead.trans heq)
        | inr htail =>
          exact ih htail
      · exact ih h
    · have hbeq : (a.id == rem) = false := beq_false_of_ne heq
      rw [ite_eq_right_iff.mpr (fun h => by simp [hbeq] at h)]
      unfold numberedIds
      split at h
      · next hnum =>
        rw [ite_eq_left hnum]
        simp only [List.mem_cons] at h ⊢
        cases h with
        | inl hhead => exact Or.inl hhead
        | inr htail => exact Or.inr (ih htail)
      · next hnum =>
        rw [ite_eq_right hnum]
        exact ih h

theorem countChip_zero_of_fresh (atts : List Att) (parts : List Part) (id : Nat)
    (hbij : Bijection atts parts)
    (hfresh : ∀ a ∈ atts, a.id ≠ id) :
    countChip id parts = 0 := by
  cases hc : countChip id parts with
  | zero => rfl
  | succ n =>
    have hpos : countChip id parts > 0 := by omega
    have hmem : id ∈ numberedIds atts := hbij.2.2.2 id hpos
    obtain ⟨a, ha, haid, _⟩ := mem_numberedIds_implies_exists_att atts id hmem
    exact absurd haid (hfresh a ha)

theorem mem_chipIds_iff_countChip_pos (cid : Nat) (ps : List Part) :
    cid ∈ chipIds ps ↔ countChip cid ps > 0 := by
  induction ps with
  | nil => simp [chipIds, countChip]
  | cons p ps ih =>
    cases p with
    | text => simp [chipIds, countChip, ih]
    | chip x =>
      by_cases h : x = cid
      · subst h
        simp [chipIds, countChip]
        omega
      · have hbeq : (x == cid) = false := beq_false_of_ne h
        have hne' : cid ≠ x := Ne.symm h
        simp [chipIds, countChip, hbeq, hne', ih]

theorem mem_chipIds_insertChipAt (cid x k : Nat) (ps : List Part) :
    x ∈ chipIds (insertChipAt cid k ps) ↔ x = cid ∨ x ∈ chipIds ps := by
  induction k generalizing ps with
  | zero =>
    simp [insertChipAt, chipIds]
  | succ k ih =>
    cases ps with
    | nil =>
      simp [insertChipAt, chipIds]
    | cons p ps =>
      cases p with
      | text =>
        simp [insertChipAt, chipIds, ih]
      | chip y =>
        simp only [insertChipAt, chipIds, List.mem_cons, ih]
        constructor
        · rintro (h | h | h)
          · exact Or.inr (Or.inl h)
          · exact Or.inl h
          · exact Or.inr (Or.inr h)
        · rintro (h | h | h)
          · exact Or.inr (Or.inl h)
          · exact Or.inl h
          · exact Or.inr (Or.inr h)

theorem nodup_chipIds_insertChipAt (cid k : Nat) (ps : List Part)
    (hnd : (chipIds ps).Nodup)
    (hnotmem : cid ∉ chipIds ps) :
    (chipIds (insertChipAt cid k ps)).Nodup := by
  induction k generalizing ps with
  | zero =>
    simp [insertChipAt, chipIds, List.nodup_cons, hnotmem, hnd]
  | succ k ih =>
    cases ps with
    | nil =>
      simp [insertChipAt, chipIds]
    | cons p ps =>
      cases p with
      | text =>
        simp [insertChipAt, chipIds, ih ps hnd hnotmem]
      | chip y =>
        simp only [chipIds, List.nodup_cons, List.mem_cons, not_or] at hnd hnotmem
        simp only [insertChipAt, chipIds, List.nodup_cons, mem_chipIds_insertChipAt, not_or]
        exact ⟨⟨Ne.symm hnotmem.1, hnd.1⟩, ih ps hnd.2 hnotmem.2⟩

theorem mem_chipIds_removeChip (rem x : Nat) (ps : List Part) :
    x ∈ chipIds (removeChip rem ps) ↔ x ≠ rem ∧ x ∈ chipIds ps := by
  induction ps with
  | nil => simp [removeChip, chipIds]
  | cons p ps ih =>
    cases p with
    | text => simp [removeChip, chipIds, ih]
    | chip y =>
      by_cases h : y = rem
      · subst h
        simp only [removeChip, beq_self_eq_true, ↓reduceIte, chipIds, List.mem_cons, ih]
        constructor
        · intro ⟨hne, hmem⟩; exact ⟨hne, Or.inr hmem⟩
        · intro ⟨hne, hmem⟩
          cases hmem with
          | inl heq => exact absurd heq hne
          | inr ht => exact ⟨hne, ht⟩
      · have hbeq : (y == rem) = false := beq_false_of_ne h
        simp only [removeChip, hbeq, Bool.false_eq_true, ↓reduceIte, chipIds, List.mem_cons, ih]
        constructor
        · intro hmem
          cases hmem with
          | inl heq => exact ⟨heq ▸ h, Or.inl heq⟩
          | inr ht => exact ⟨ht.1, Or.inr ht.2⟩
        · intro ⟨hne, hmem⟩
          cases hmem with
          | inl heq => exact Or.inl heq
          | inr ht => exact Or.inr ⟨hne, ht⟩

theorem nodup_chipIds_removeChip (rem : Nat) (ps : List Part)
    (hnd : (chipIds ps).Nodup) :
    (chipIds (removeChip rem ps)).Nodup := by
  induction ps with
  | nil => simp [removeChip, chipIds]
  | cons p ps ih =>
    cases p with
    | text => simp [removeChip, chipIds, ih hnd]
    | chip y =>
      simp only [chipIds, List.nodup_cons] at hnd
      by_cases h : y = rem
      · subst h
        simp [removeChip, ih hnd.2]
      · have hbeq : (y == rem) = false := beq_false_of_ne h
        simp only [removeChip, hbeq, Bool.false_eq_true, ↓reduceIte,
          chipIds, List.nodup_cons, mem_chipIds_removeChip]
        exact ⟨fun ⟨_, hm⟩ => hnd.1 hm, ih hnd.2⟩

theorem nodup_numberedIds_removeAtt (rem : Nat) (atts : List Att)
    (hnd : (numberedIds atts).Nodup) :
    (numberedIds (removeAtt rem atts)).Nodup := by
  induction atts with
  | nil => simp [removeAtt, numberedIds]
  | cons a rest ih =>
    unfold numberedIds at hnd
    unfold removeAtt
    by_cases heq : a.id = rem
    · have hbeq : (a.id == rem) = true := beq_iff_eq.mpr heq
      rw [ite_eq_left hbeq]
      split at hnd
      · simp only [List.nodup_cons] at hnd
        exact ih hnd.2
      · exact ih hnd
    · have hbeq : (a.id == rem) = false := beq_false_of_ne heq
      rw [ite_eq_right_iff.mpr (fun hb => by simp [hbeq] at hb)]
      unfold numberedIds
      split at hnd
      · next hnum =>
        rw [ite_eq_left hnum]
        simp only [List.nodup_cons] at hnd ⊢
        refine ⟨?_, ih hnd.2⟩
        intro hmem
        have : a.id ∈ numberedIds rest := by
          clear hnd ih hbeq hnum
          induction rest with
          | nil => simp [removeAtt, numberedIds] at hmem
          | cons b bs ih2 =>
            unfold removeAtt at hmem
            by_cases hbr : b.id = rem
            · have hbbeq : (b.id == rem) = true := beq_iff_eq.mpr hbr
              rw [ite_eq_left hbbeq] at hmem
              unfold numberedIds
              split
              · exact List.mem_cons_of_mem _ (ih2 hmem)
              · exact ih2 hmem
            · have hbbeq : (b.id == rem) = false := beq_false_of_ne hbr
              rw [ite_eq_right_iff.mpr (fun hb => by simp [hbbeq] at hb)] at hmem
              unfold numberedIds at hmem ⊢
              split at hmem
              · next hbnum =>
                rw [ite_eq_left hbnum]
                simp only [List.mem_cons] at hmem ⊢
                cases hmem with
                | inl hh => exact Or.inl hh
                | inr ht => exact Or.inr (ih2 ht)
              · next hbnum =>
                rw [ite_eq_right hbnum]
                exact ih2 hmem
        exact hnd.1 this
      · next hnum =>
        rw [ite_eq_right hnum]
        exact ih hnd

theorem insert_preserves_bijection (atts : List Att) (parts : List Part)
    (a : Att) (k : Nat)
    (hbij : Bijection atts parts)
    (hfresh : ∀ b ∈ atts, b.id ≠ a.id) :
    Bijection (a :: atts) (if isNumbered a.kind then insertChipAt a.id k parts else parts) := by
  have hzero : countChip a.id parts = 0 := countChip_zero_of_fresh atts parts a.id hbij hfresh
  have hnot_chip : a.id ∉ chipIds parts := by
    intro hm
    have hpos := (mem_chipIds_iff_countChip_pos a.id parts).mp hm
    omega
  have hnot_num : a.id ∉ numberedIds atts := by
    intro hm
    obtain ⟨b, hb, hbid, _⟩ := mem_numberedIds_implies_exists_att atts a.id hm
    exact hfresh b hb hbid
  cases hnum : isNumbered a.kind with
  | false =>
    simp only [Bool.false_eq_true, ↓reduceIte]
    refine ⟨?_, hbij.2.1, ?_, ?_⟩
    · simp only [numberedIds, hnum, Bool.false_eq_true, ↓reduceIte]
      exact hbij.1
    · intro b hb
      simp only [List.mem_cons] at hb
      cases hb with
      | inl heq =>
        subst heq
        simp only [hnum, Bool.false_eq_true, ↓reduceIte]
        exact hzero
      | inr htail =>
        exact hbij.2.2.1 b htail
    · intro id hpos
      simp only [numberedIds, hnum, Bool.false_eq_true, ↓reduceIte]
      exact hbij.2.2.2 id hpos
  | true =>
    simp only [↓reduceIte]
    refine ⟨?_, ?_, ?_, ?_⟩
    · simp only [numberedIds, hnum, ↓reduceIte, List.nodup_cons]
      exact ⟨hnot_num, hbij.1⟩
    · exact nodup_chipIds_insertChipAt a.id k parts hbij.2.1 hnot_chip
    · intro b hb
      simp only [List.mem_cons] at hb
      cases hb with
      | inl heq =>
        subst heq
        simp only [hnum, ↓reduceIte]
        rw [countChip_insert_same, hzero]
      | inr htail =>
        have hne : b.id ≠ a.id := hfresh b htail
        rw [countChip_insert_other a.id b.id k parts hne]
        exact hbij.2.2.1 b htail
    · intro id hpos
      simp only [numberedIds, hnum, ↓reduceIte, List.mem_cons]
      by_cases heq : id = a.id
      · exact Or.inl heq
      · right
        rw [countChip_insert_other a.id id k parts heq] at hpos
        exact hbij.2.2.2 id hpos

theorem remove_preserves_bijection (atts : List Att) (parts : List Part) (rem : Nat)
    (hbij : Bijection atts parts) :
    Bijection (removeAtt rem atts) (removeChip rem parts) := by
  refine ⟨nodup_numberedIds_removeAtt rem atts hbij.1, nodup_chipIds_removeChip rem parts hbij.2.1, ?_, ?_⟩
  · intro b hb
    have hmem_orig : b ∈ atts ∧ b.id ≠ rem := by
      clear hbij
      induction atts with
      | nil => simp [removeAtt] at hb
      | cons a rest ih =>
        unfold removeAtt at hb
        by_cases heq : a.id = rem
        · have hbeq : (a.id == rem) = true := beq_iff_eq.mpr heq
          rw [ite_eq_left hbeq] at hb
          obtain ⟨h1, h2⟩ := ih hb
          exact ⟨List.Mem.tail _ h1, h2⟩
        · have hbeq : (a.id == rem) = false := beq_false_of_ne heq
          rw [ite_eq_right_iff.mpr (fun h => by simp [hbeq] at h)] at hb
          simp only [List.mem_cons] at hb
          cases hb with
          | inl hhead =>
            subst hhead
            exact ⟨List.Mem.head _, heq⟩
          | inr htail =>
            obtain ⟨h1, h2⟩ := ih htail
            exact ⟨List.Mem.tail _ h1, h2⟩
    rw [countChip_remove_other rem b.id parts hmem_orig.2]
    exact hbij.2.2.1 b hmem_orig.1
  · intro id hpos
    by_cases heq : id = rem
    · subst heq
      rw [countChip_remove_same] at hpos
      omega
    · rw [countChip_remove_other rem id parts heq] at hpos
      exact mem_numberedIds_removeAtt_of_ne atts rem id heq (hbij.2.2.2 id hpos)

theorem assignRanksFrom_fst (next : Nat) (atts : List Att) :
    (assignRanksFrom next atts).map Prod.fst = numberedIds atts := by
  induction atts generalizing next with
  | nil => rfl
  | cons a rest ih =>
    unfold assignRanksFrom numberedIds
    split
    · simp [ih]
    · exact ih next

theorem assignRanksFrom_snd (next : Nat) (atts : List Att) :
    (assignRanksFrom next atts).map Prod.snd = List.range' next (numberedIds atts).length := by
  induction atts generalizing next with
  | nil => rfl
  | cons a rest ih =>
    unfold assignRanksFrom numberedIds
    split
    · simp [List.range', ih]
    · exact ih next

theorem assigned_ranks_contiguous (atts : List Att) :
    (assignRanks atts).map Prod.fst = numberedIds atts
    ∧ (assignRanks atts).map Prod.snd = List.range' 1 (numberedIds atts).length := by
  exact ⟨assignRanksFrom_fst 1 atts, assignRanksFrom_snd 1 atts⟩

theorem non_image_and_converted_not_numbered (id : Nat) (rest : List Att) :
    numberedIds ({ id := id, kind := Kind.file } :: rest) = numberedIds rest
    ∧ numberedIds ({ id := id, kind := Kind.conv } :: rest) = numberedIds rest := by
  simp [numberedIds, isNumbered]

inductive Os where
  | mac
  | windows
deriving DecidableEq, Repr

inductive Modifier where
  | shiftMac
  | shiftWin
deriving DecidableEq, Repr

def osModifier : Os → Modifier
  | Os.mac => Modifier.shiftMac
  | Os.windows => Modifier.shiftWin

def effortShortcutLabel : Os → String
  | Os.mac => "⇧↑"
  | Os.windows => "Shift+↑"

def isShiftOnlyForOs (o : Os) (m : Modifier) (otherMod : Bool) : Bool :=
  (m == osModifier o) && !otherMod

structure KeyCtx where
  focusEditor : Bool
  ownerNone : Bool
  ime : Bool
  locked : Bool
  empty : Bool
  pending : Bool
  held : Bool
  otherMod : Bool
  repeatKey : Bool
  handled : Bool
  levelCount : Nat
deriving DecidableEq, Repr

def shouldFireEffortCycle (o : Os) (m : Modifier) (c : KeyCtx) : Bool :=
  c.focusEditor
  && c.ownerNone
  && !c.ime
  && !c.locked
  && c.empty
  && !c.pending
  && !c.held
  && isShiftOnlyForOs o m c.otherMod
  && !c.repeatKey
  && !c.handled
  && (c.levelCount >= 2)

theorem fire_implies_empty_no_ime_exact (o : Os) (m : Modifier) (c : KeyCtx)
    (h : shouldFireEffortCycle o m c = true) :
    c.empty = true ∧ c.ime = false ∧ c.ownerNone = true ∧ isShiftOnlyForOs o m c.otherMod = true := by
  unfold shouldFireEffortCycle at h
  simp only [Bool.and_eq_true, Bool.not_eq_true'] at h
  exact ⟨h.1.1.1.1.1.1.2, h.1.1.1.1.1.1.1.1.2, h.1.1.1.1.1.1.1.1.1.2, h.1.1.1.2⟩

theorem non_empty_never_fires_mac_or_windows (c : KeyCtx) (hne : c.empty = false) :
    shouldFireEffortCycle Os.mac (osModifier Os.mac) c = false
    ∧ shouldFireEffortCycle Os.windows (osModifier Os.windows) c = false := by
  unfold shouldFireEffortCycle
  simp [hne]

theorem os_labels_distinct :
    effortShortcutLabel Os.mac ≠ effortShortcutLabel Os.windows := by
  simp [effortShortcutLabel]

theorem wrong_os_modifier_never_fires (c : KeyCtx) :
    shouldFireEffortCycle Os.mac (osModifier Os.windows) c = false
    ∧ shouldFireEffortCycle Os.windows (osModifier Os.mac) c = false := by
  unfold shouldFireEffortCycle isShiftOnlyForOs osModifier
  simp

theorem mac_windows_parity (c : KeyCtx) :
    shouldFireEffortCycle Os.mac (osModifier Os.mac) c =
    shouldFireEffortCycle Os.windows (osModifier Os.windows) c := by
  unfold shouldFireEffortCycle isShiftOnlyForOs osModifier
  simp

end ComposerInvariants
