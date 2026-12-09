module
prelude
public import Expected
import Anneal.InitLemmas
import Anneal.AiPcc.MirPcc
import Anneal.MirSymExec
import Anneal.MirSymExec.SymTree
import Anneal.MirSymExecCall
import Anneal.MirWp

namespace Proof

open Anneal.InitLemmas
open Trusted.MirAst Trusted.MirSemantics Anneal.MirWp Anneal.MirSymExec
open Anneal.MirSymExec.SymTree Anneal.MirSymExecCall Anneal.MirTotal
open Anneal.AiPcc Anneal.PureLift.BvLin

private theorem checkVal_u64 (a : BitVec 64) :
    checkVal (Spec.u64Val a) (.int .i64 false) = true := by
  have hBits : (BitVec.ofNat 128 a.toNat).toNat < intWidthModulus .i64 := by
    rw [bv_toNat_ofNat]
    exact Nat.lt_of_le_of_lt (Nat.mod_le _ _) a.isLt
  exact checkVal_scalar_of_toNat_lt hBits

private theorem checkVal_u8 (a : BitVec 8) :
    checkVal (Spec.u8Val a) (.int .i8 false) = true := by
  have hBits : (BitVec.ofNat 128 a.toNat).toNat < intWidthModulus .i8 := by
    rw [bv_toNat_ofNat]
    exact Nat.lt_of_le_of_lt (Nat.mod_le _ _) a.isLt
  exact checkVal_scalar_of_toNat_lt hBits

private theorem trunc_u64 (a : BitVec 64) :
    truncateBitsComp .i64 (BitVec.ofNat 128 a.toNat) = BitVec.ofNat 128 a.toNat :=
  truncateBitsComp_bitVec_of_lt a (by decide)

private theorem trunc_u8 (a : BitVec 8) :
    truncateBitsComp .i8 (BitVec.ofNat 128 a.toNat) = BitVec.ofNat 128 a.toNat :=
  truncateBitsComp_bitVec_of_lt a (by decide)

private theorem decodeScalar_u64 (x : BitVec 64) :
    decodeScalar ⟨.i64, false, BitVec.ofNat 128 x.toNat⟩ = Int.ofNat x.toNat := by
  dsimp only [decodeScalar]
  rw [ite_false_of (by decide), ← truncateBitsComp_eq, trunc_u64 x, bv_toNat_ofNat,
      Anneal.AiPcc.nat_mod_eq_of_lt (Nat.lt_trans x.isLt (by decide))]

private theorem decodeScalar_u8 (x : BitVec 8) :
    decodeScalar ⟨.i8, false, BitVec.ofNat 128 x.toNat⟩ = Int.ofNat x.toNat := by
  dsimp only [decodeScalar]
  rw [ite_false_of (by decide), ← truncateBitsComp_eq, trunc_u8 x, bv_toNat_ofNat,
      Anneal.AiPcc.nat_mod_eq_of_lt (Nat.lt_trans x.isLt (by decide))]

private theorem decodeScalar_lit {w : IntWidth} (b : BitVec 128) (hW : w = .i64 ∨ w = .i8)
    (n : Nat) (hLt : n < Nat.pow 2 w.bitWidth) (hTrunc : truncateBitsComp w b = BitVec.ofNat 128 n) :
    decodeScalar ⟨w, false, b⟩ = Int.ofNat n := by
  dsimp only [decodeScalar]
  rw [ite_false_of (by decide), ← truncateBitsComp_eq, hTrunc, bv_toNat_ofNat]
  cases hW with
  | inl h =>
    subst h
    have hMod : n < Nat.pow 2 128 := Nat.lt_trans hLt (by decide)
    rw [Anneal.AiPcc.nat_mod_eq_of_lt hMod]
  | inr h =>
    subst h
    have hMod : n < Nat.pow 2 128 := Nat.lt_trans hLt (by decide)
    rw [Anneal.AiPcc.nat_mod_eq_of_lt hMod]

private theorem body0_verified :
    BodyVerified Captured.program 0 Captured.body_0
      (Spec.specs.safety Captured.body_0.identity) :=
  AutoProve.bodyVerified_of_autoVerifyAcyclic rfl rfl rfl

private theorem body1_verified :
    BodyVerified Captured.program 1 Captured.body_1
      (Spec.specs.safety Captured.body_1.identity) :=
  AutoProve.bodyVerified_of_autoVerifyAcyclic rfl rfl rfl

private theorem body2_verified :
    BodyVerified Captured.program 2 Captured.body_2
      (Spec.specs.safety Captured.body_2.identity) :=
  AutoProve.bodyVerified_of_autoVerifyAcyclic rfl rfl rfl

private theorem body3_verified :
    BodyVerified Captured.program 3 Captured.body_3
      (Spec.specs.safety Captured.body_3.identity) :=
  AutoProve.bodyVerified_of_autoVerifyAcyclic rfl rfl rfl

private noncomputable def condsEmpty : List SymCond → Bool
  | [] => true
  | _ :: _ => false

private theorem condsEmpty_sound {env : SymEnv} :
    ∀ {cs : List SymCond}, condsEmpty cs = true → condsHold env cs = true
  | [], _ => rfl
  | _ :: _, h => by cases h

private noncomputable def valEqBool : Val → Val → Bool
  | .bool a, .bool b => a == b
  | .scalar a, .scalar b =>
    intWidthBeqComp a.width b.width && boolBeqComp a.signed b.signed && (a.bits == b.bits)
  | _, _ => false

private theorem valEqBool_sound {u v : Val} (h : valEqBool u v = true) : u = v := by
  cases u with
  | bool a =>
    cases v with
    | bool b => exact congrArg Val.bool (eq_of_beq h)
    | _ => cases h
  | scalar a =>
    cases v with
    | scalar b =>
      cases a with | mk aw as ab =>
      cases b with | mk bw bs bb =>
      change (intWidthBeqComp aw bw && boolBeqComp as bs && (ab == bb)) = true at h
      cases h1 : intWidthBeqComp aw bw with
      | false => rw [h1] at h; cases h
      | true =>
        cases h2 : boolBeqComp as bs with
        | false => rw [h1, h2] at h; cases h
        | true =>
          rw [h1, h2] at h
          change (ab == bb) = true at h
          rw [intWidthBeqComp_eq] at h1
          rw [boolBeqComp_eq] at h2
          have hw : aw = bw := IntWidth.beq_iff.mp h1
          have hs : as = bs := eq_of_beq h2
          have hb : ab = bb := eq_of_beq h
          subst hw hs hb
          rfl
    | _ => cases h
  | _ => cases h

private noncomputable def symVarEq : SymScalar → SymScalar → Bool
  | .var id1 w1 s1, .var id2 w2 s2 =>
    Nat.beq id1 id2 && intWidthBeqComp w1 w2 && boolBeqComp s1 s2
  | _, _ => false

private theorem symVarEq_sound {l r : SymScalar} (h : symVarEq l r = true) : l = r := by
  cases l with
  | var i1 w1 s1 =>
    cases r with
    | var i2 w2 s2 =>
      change (Nat.beq i1 i2 && intWidthBeqComp w1 w2 && boolBeqComp s1 s2) = true at h
      cases h1 : Nat.beq i1 i2 with
      | false => rw [h1] at h; cases h
      | true =>
        cases h2 : intWidthBeqComp w1 w2 with
        | false => rw [h1, h2] at h; cases h
        | true =>
          rw [h1, h2] at h
          change boolBeqComp s1 s2 = true at h
          rw [intWidthBeqComp_eq] at h2
          rw [boolBeqComp_eq] at h
          have hi : i1 = i2 := Nat.eq_of_beq_eq_true h1
          have hw : w1 = w2 := IntWidth.beq_iff.mp h2
          have hs : s1 = s2 := eq_of_beq h
          subst hi hw hs
          rfl
    | _ => cases h
  | _ => cases h

private theorem bne_self_false {α : Type} [BEq α] [LawfulBEq α] (x : α) :
    (x != x) = false := by
  unfold bne
  rw [beq_self_eq_true x]
  rfl

private theorem cmp_eq_self (sv : ScalarVal) :
    evalBinOpComp .eq (.scalar sv) (.scalar sv) = .ok (.bool true) := by
  rw [evalBinOpComp_eq]
  cases sv with
  | mk w s bits =>
    cases w <;> cases s <;>
      exact congrArg (fun b => Except.ok (Val.bool b)) (beq_self_eq_true _)

private theorem cmp_le_self (sv : ScalarVal) :
    evalBinOpComp .le (.scalar sv) (.scalar sv) = .ok (.bool true) := by
  rw [evalBinOpComp_eq]
  cases sv with
  | mk w s bits =>
    cases w <;> cases s <;>
      exact congrArg (fun b => Except.ok (Val.bool b)) (decide_eq_true (int_le_refl _))

private theorem cmp_ge_self (sv : ScalarVal) :
    evalBinOpComp .ge (.scalar sv) (.scalar sv) = .ok (.bool true) := by
  rw [evalBinOpComp_eq]
  cases sv with
  | mk w s bits =>
    cases w <;> cases s <;>
      exact congrArg (fun b => Except.ok (Val.bool b)) (decide_eq_true (int_le_refl _))

private theorem cmp_ne_self (sv : ScalarVal) :
    evalBinOpComp .ne (.scalar sv) (.scalar sv) = .ok (.bool false) := by
  rw [evalBinOpComp_eq]
  cases sv with
  | mk w s bits =>
    cases w <;> cases s <;>
      exact congrArg (fun b => Except.ok (Val.bool b)) (bne_self_false _)

private theorem cmp_lt_self (sv : ScalarVal) :
    evalBinOpComp .lt (.scalar sv) (.scalar sv) = .ok (.bool false) := by
  rw [evalBinOpComp_eq]
  cases sv with
  | mk w s bits =>
    cases w <;> cases s <;>
      exact congrArg (fun b => Except.ok (Val.bool b))
        (decide_eq_false (int_not_lt_of_ge (int_le_refl _)))

private theorem cmp_gt_self (sv : ScalarVal) :
    evalBinOpComp .gt (.scalar sv) (.scalar sv) = .ok (.bool false) := by
  rw [evalBinOpComp_eq]
  cases sv with
  | mk w s bits =>
    cases w <;> cases s <;>
      exact congrArg (fun b => Except.ok (Val.bool b))
        (decide_eq_false (int_not_lt_of_ge (int_le_refl _)))

private theorem int_ofNat_beq_false {a b : Nat} (hNe : a ≠ b) :
    (Int.ofNat a == Int.ofNat b) = false := by
  cases h : Int.ofNat a == Int.ofNat b with
  | false => rfl
  | true =>
    have hEq := eq_of_beq h
    injection hEq with hNat
    exact False.elim (hNe hNat)

private theorem cmp_ofNat_lt_eval {w : IntWidth} {a b : Nat} (hLt : a < b)
    (ba bb : BitVec 128)
    (hda : decodeScalar ⟨w, false, ba⟩ = Int.ofNat a)
    (hdb : decodeScalar ⟨w, false, bb⟩ = Int.ofNat b) :
    (∀ op, (op = .lt ∨ op = .le ∨ op = .ne) →
      evalBinOpComp op (.scalar ⟨w, false, ba⟩) (.scalar ⟨w, false, bb⟩) = .ok (.bool true)) ∧
    (∀ op, (op = .gt ∨ op = .ge ∨ op = .eq) →
      evalBinOpComp op (.scalar ⟨w, false, ba⟩) (.scalar ⟨w, false, bb⟩) = .ok (.bool false)) ∧
    (∀ op, (op = .gt ∨ op = .ge ∨ op = .ne) →
      evalBinOpComp op (.scalar ⟨w, false, bb⟩) (.scalar ⟨w, false, ba⟩) = .ok (.bool true)) ∧
    (∀ op, (op = .lt ∨ op = .le ∨ op = .eq) →
      evalBinOpComp op (.scalar ⟨w, false, bb⟩) (.scalar ⟨w, false, ba⟩) = .ok (.bool false)) := by
  have hLe : a ≤ b := Nat.le_of_lt hLt
  have hNe : a ≠ b := Nat.ne_of_lt hLt
  have hNeRev : b ≠ a := fun h => hNe h.symm
  have hILt : Int.ofNat a < Int.ofNat b := (int_ofNat_lt_iff a b).mpr hLt
  have hILe : Int.ofNat a ≤ Int.ofNat b := (int_ofNat_le_iff a b).mpr hLe
  have hNotLtRev : ¬ (Int.ofNat b < Int.ofNat a) := fun h =>
    Nat.lt_asymm hLt ((int_ofNat_lt_iff b a).mp h)
  have hNotLeRev : ¬ (Int.ofNat b ≤ Int.ofNat a) := fun h =>
    Nat.not_le_of_lt hLt ((int_ofNat_le_iff b a).mp h)
  have hBeqF := int_ofNat_beq_false hNe
  have hBeqFRev := int_ofNat_beq_false hNeRev
  have hBneT : (Int.ofNat a != Int.ofNat b) = true := by
    unfold bne; rw [hBeqF]; rfl
  have hBneTRev : (Int.ofNat b != Int.ofNat a) = true := by
    unfold bne; rw [hBeqFRev]; rfl
  refine ⟨?_, ?_, ?_, ?_⟩
  · intro op hOp
    rw [evalBinOpComp_eq]
    cases hOp with
    | inl h =>
      subst h
      cases w <;> (dsimp only [evalBinOp]; rw [hda, hdb]; exact congrArg (fun x => Except.ok (Val.bool x)) (decide_eq_true hILt))
    | inr h =>
      cases h with
      | inl h =>
        subst h
        cases w <;> (dsimp only [evalBinOp]; rw [hda, hdb]; exact congrArg (fun x => Except.ok (Val.bool x)) (decide_eq_true hILe))
      | inr h =>
        subst h
        cases w <;> (dsimp only [evalBinOp]; rw [hda, hdb, hBneT]; rfl)
  · intro op hOp
    rw [evalBinOpComp_eq]
    cases hOp with
    | inl h =>
      subst h
      cases w <;> (dsimp only [evalBinOp]; rw [hda, hdb]; exact congrArg (fun x => Except.ok (Val.bool x)) (decide_eq_false hNotLtRev))
    | inr h =>
      cases h with
      | inl h =>
        subst h
        cases w <;> (dsimp only [evalBinOp]; rw [hda, hdb]; exact congrArg (fun x => Except.ok (Val.bool x)) (decide_eq_false hNotLeRev))
      | inr h =>
        subst h
        cases w <;> (dsimp only [evalBinOp]; rw [hda, hdb, hBeqF]; rfl)
  · intro op hOp
    rw [evalBinOpComp_eq]
    cases hOp with
    | inl h =>
      subst h
      cases w <;> (dsimp only [evalBinOp]; rw [hda, hdb]; exact congrArg (fun x => Except.ok (Val.bool x)) (decide_eq_true hILt))
    | inr h =>
      cases h with
      | inl h =>
        subst h
        cases w <;> (dsimp only [evalBinOp]; rw [hda, hdb]; exact congrArg (fun x => Except.ok (Val.bool x)) (decide_eq_true hILe))
      | inr h =>
        subst h
        cases w <;> (dsimp only [evalBinOp]; rw [hda, hdb, hBneTRev]; rfl)
  · intro op hOp
    rw [evalBinOpComp_eq]
    cases hOp with
    | inl h =>
      subst h
      cases w <;> (dsimp only [evalBinOp]; rw [hda, hdb]; exact congrArg (fun x => Except.ok (Val.bool x)) (decide_eq_false hNotLtRev))
    | inr h =>
      cases h with
      | inl h =>
        subst h
        cases w <;> (dsimp only [evalBinOp]; rw [hda, hdb]; exact congrArg (fun x => Except.ok (Val.bool x)) (decide_eq_false hNotLeRev))
      | inr h =>
        subst h
        cases w <;> (dsimp only [evalBinOp]; rw [hda, hdb, hBeqFRev]; rfl)

private inductive RelAssump where
  | none
  | var0LtVar1
  | var1LtVar0
  | var0U8Ge3

private noncomputable def assumpHolds (a : RelAssump) (env : SymEnv) : Prop :=
  match a with
  | .none => True
  | .var0LtVar1 => ∃ x y : BitVec 64, env 0 = Spec.u64Val x ∧ env 1 = Spec.u64Val y ∧ x.toNat < y.toNat
  | .var1LtVar0 => ∃ x y : BitVec 64, env 0 = Spec.u64Val x ∧ env 1 = Spec.u64Val y ∧ y.toNat < x.toNat
  | .var0U8Ge3 => ∃ t : BitVec 8, env 0 = Spec.u8Val t ∧ 3 ≤ t.toNat

private noncomputable def isUnsignedVar (id : Nat) (w : IntWidth) : SymScalar → Bool
  | .var i vw s => Nat.beq i id && intWidthBeqComp vw w && boolBeqComp s false
  | _ => false

private theorem isUnsignedVar_eval {id : Nat} {w : IntWidth} {sc : SymScalar}
    (h : isUnsignedVar id w sc = true) :
    sc = .var id w false := by
  cases sc with
  | var i vw s =>
    change (Nat.beq i id && intWidthBeqComp vw w && boolBeqComp s false) = true at h
    cases h1 : Nat.beq i id with
    | false => rw [h1] at h; cases h
    | true =>
      cases h2 : intWidthBeqComp vw w with
      | false => rw [h1, h2] at h; cases h
      | true =>
        rw [h1, h2] at h
        change boolBeqComp s false = true at h
        rw [intWidthBeqComp_eq] at h2
        rw [boolBeqComp_eq] at h
        have hi := Nat.eq_of_beq_eq_true h1
        have hw := IntWidth.beq_iff.mp h2
        have hs := eq_of_beq h
        subst hi hw hs
        rfl
  | _ => cases h

private noncomputable def isU64ZeroLit : SymScalar → Bool
  | .lit sv =>
    intWidthBeqComp sv.width .i64 && boolBeqComp sv.signed false &&
      (truncateBitsComp .i64 sv.bits == BitVec.ofNat 128 0)
  | _ => false

private theorem isU64ZeroLit_eval {sc : SymScalar} (h : isU64ZeroLit sc = true) (env : SymEnv) :
    sc.eval env = ⟨.i64, false, BitVec.ofNat 128 0⟩ ∧
      decodeScalar (sc.eval env) = Int.ofNat 0 := by
  cases sc with
  | lit sv =>
    cases sv with | mk sw ss sb =>
    change (intWidthBeqComp sw .i64 && boolBeqComp ss false &&
      (truncateBitsComp .i64 sb == BitVec.ofNat 128 0)) = true at h
    cases h1 : intWidthBeqComp sw .i64 with
    | false => rw [h1] at h; cases h
    | true =>
      cases h2 : boolBeqComp ss false with
      | false => rw [h1, h2] at h; cases h
      | true =>
        rw [h1, h2] at h
        change (truncateBitsComp .i64 sb == BitVec.ofNat 128 0) = true at h
        rw [intWidthBeqComp_eq] at h1
        rw [boolBeqComp_eq] at h2
        have hw := IntWidth.beq_iff.mp h1
        have hs := eq_of_beq h2
        have hb := eq_of_beq h
        subst hw hs
        refine ⟨congrArg (ScalarVal.mk .i64 false) hb, ?_⟩
        dsimp only [SymScalar.eval]
        rw [hb]
        exact decodeScalar_lit (BitVec.ofNat 128 0) (Or.inl rfl) 0 (by decide) rfl
  | _ => cases h

private noncomputable def smallU8LitVal? : SymScalar → Option Nat
  | .lit sv =>
    if intWidthBeqComp sv.width .i8 && boolBeqComp sv.signed false then
      let b := truncateBitsComp .i8 sv.bits
      if b == BitVec.ofNat 128 0 then some 0
      else if b == BitVec.ofNat 128 1 then some 1
      else if b == BitVec.ofNat 128 2 then some 2
      else none
    else none
  | _ => none

private theorem smallU8LitVal?_sound {sc : SymScalar} {n : Nat}
    (h : smallU8LitVal? sc = some n) (env : SymEnv) :
    ∃ bits : BitVec 128, sc.eval env = ⟨.i8, false, bits⟩ ∧
      decodeScalar ⟨.i8, false, bits⟩ = Int.ofNat n ∧ n < 3 := by
  cases sc with
  | lit sv =>
    cases sv with | mk sw ss sb =>
    change (if intWidthBeqComp sw .i8 && boolBeqComp ss false then _ else none) = some n at h
    cases h1 : intWidthBeqComp sw .i8 with
    | false => rw [h1] at h; cases h
    | true =>
      cases h2 : boolBeqComp ss false with
      | false => rw [h1, h2] at h; cases h
      | true =>
        rw [h1, h2] at h
        rw [intWidthBeqComp_eq] at h1
        rw [boolBeqComp_eq] at h2
        have hw := IntWidth.beq_iff.mp h1
        have hs := eq_of_beq h2
        subst hw hs
        change (if truncateBitsComp .i8 sb == BitVec.ofNat 128 0 then some 0
          else if truncateBitsComp .i8 sb == BitVec.ofNat 128 1 then some 1
          else if truncateBitsComp .i8 sb == BitVec.ofNat 128 2 then some 2
          else none) = some n at h
        cases hc0 : truncateBitsComp .i8 sb == BitVec.ofNat 128 0 with
        | true =>
          rw [hc0] at h
          cases h
          refine ⟨BitVec.ofNat 128 0, congrArg (ScalarVal.mk .i8 false) (eq_of_beq hc0), ?_, by decide⟩
          exact decodeScalar_lit (BitVec.ofNat 128 0) (Or.inr rfl) 0 (by decide) rfl
        | false =>
          rw [hc0] at h
          cases hc1 : truncateBitsComp .i8 sb == BitVec.ofNat 128 1 with
          | true =>
            rw [hc1] at h
            cases h
            refine ⟨BitVec.ofNat 128 1, congrArg (ScalarVal.mk .i8 false) (eq_of_beq hc1), ?_, by decide⟩
            exact decodeScalar_lit (BitVec.ofNat 128 1) (Or.inr rfl) 1 (by decide) rfl
          | false =>
            rw [hc1] at h
            cases hc2 : truncateBitsComp .i8 sb == BitVec.ofNat 128 2 with
            | true =>
              rw [hc2] at h
              cases h
              refine ⟨BitVec.ofNat 128 2, congrArg (ScalarVal.mk .i8 false) (eq_of_beq hc2), ?_, by decide⟩
              exact decodeScalar_lit (BitVec.ofNat 128 2) (Or.inr rfl) 2 (by decide) rfl
            | false => rw [hc2] at h; cases h
  | _ => cases h

private noncomputable def cmpConstLtDir (op : BinOp) : Option Bool :=
  match op with
  | .lt | .le | .ne => some true
  | .gt | .ge | .eq => some false
  | _ => none

private noncomputable def cmpConstGtDir (op : BinOp) : Option Bool :=
  match op with
  | .gt | .ge | .ne => some true
  | .lt | .le | .eq => some false
  | _ => none

private noncomputable def cmpConst? (a : RelAssump) (op : BinOp) (l r : SymScalar) : Option Bool :=
  if symVarEq l r then
    match op with
    | .eq | .le | .ge => some true
    | .ne | .lt | .gt => some false
    | _ => none
  else
    match a with
    | .none => none
    | .var0LtVar1 =>
      if isUnsignedVar 0 .i64 l && isUnsignedVar 1 .i64 r then cmpConstLtDir op
      else if isUnsignedVar 1 .i64 l && isUnsignedVar 0 .i64 r then cmpConstGtDir op
      else if isU64ZeroLit l && isUnsignedVar 1 .i64 r then cmpConstLtDir op
      else if isUnsignedVar 1 .i64 l && isU64ZeroLit r then cmpConstGtDir op
      else none
    | .var1LtVar0 =>
      if isUnsignedVar 1 .i64 l && isUnsignedVar 0 .i64 r then cmpConstLtDir op
      else if isUnsignedVar 0 .i64 l && isUnsignedVar 1 .i64 r then cmpConstGtDir op
      else if isU64ZeroLit l && isUnsignedVar 0 .i64 r then cmpConstLtDir op
      else if isUnsignedVar 0 .i64 l && isU64ZeroLit r then cmpConstGtDir op
      else none
    | .var0U8Ge3 =>
      if isUnsignedVar 0 .i8 l then
        match smallU8LitVal? r with
        | some _ =>
          match op with
          | .eq => some false
          | .ne => some true
          | _ => none
        | none => none
      else if isUnsignedVar 0 .i8 r then
        match smallU8LitVal? l with
        | some _ =>
          match op with
          | .eq => some false
          | .ne => some true
          | _ => none
        | none => none
      else none

private theorem cmpConstLtDir_sound {w : IntWidth} {x y : Nat} (hLt : x < y)
    {bx by_ : BitVec 128}
    (hdx : decodeScalar ⟨w, false, bx⟩ = Int.ofNat x)
    (hdy : decodeScalar ⟨w, false, by_⟩ = Int.ofNat y)
    {op : BinOp} {res : Bool} (hDir : cmpConstLtDir op = some res) :
    evalBinOpComp op (.scalar ⟨w, false, bx⟩) (.scalar ⟨w, false, by_⟩) = .ok (.bool res) := by
  have hAll := cmp_ofNat_lt_eval hLt bx by_ hdx hdy
  cases op with
  | lt => cases hDir; exact hAll.1 .lt (Or.inl rfl)
  | le => cases hDir; exact hAll.1 .le (Or.inr (Or.inl rfl))
  | ne => cases hDir; exact hAll.1 .ne (Or.inr (Or.inr rfl))
  | gt => cases hDir; exact hAll.2.1 .gt (Or.inl rfl)
  | ge => cases hDir; exact hAll.2.1 .ge (Or.inr (Or.inl rfl))
  | eq => cases hDir; exact hAll.2.1 .eq (Or.inr (Or.inr rfl))
  | _ => cases hDir

private theorem cmpConstGtDir_sound {w : IntWidth} {x y : Nat} (hLt : x < y)
    {bx by_ : BitVec 128}
    (hdx : decodeScalar ⟨w, false, bx⟩ = Int.ofNat x)
    (hdy : decodeScalar ⟨w, false, by_⟩ = Int.ofNat y)
    {op : BinOp} {res : Bool} (hDir : cmpConstGtDir op = some res) :
    evalBinOpComp op (.scalar ⟨w, false, by_⟩) (.scalar ⟨w, false, bx⟩) = .ok (.bool res) := by
  have hAll := cmp_ofNat_lt_eval hLt bx by_ hdx hdy
  cases op with
  | gt => cases hDir; exact hAll.2.2.1 .gt (Or.inl rfl)
  | ge => cases hDir; exact hAll.2.2.1 .ge (Or.inr (Or.inl rfl))
  | ne => cases hDir; exact hAll.2.2.1 .ne (Or.inr (Or.inr rfl))
  | lt => cases hDir; exact hAll.2.2.2 .lt (Or.inl rfl)
  | le => cases hDir; exact hAll.2.2.2 .le (Or.inr (Or.inl rfl))
  | eq => cases hDir; exact hAll.2.2.2 .eq (Or.inr (Or.inr rfl))
  | _ => cases hDir

private theorem symVar_u64_eval (env : SymEnv) {id : Nat} {x : BitVec 64}
    (hEnv : env id = Spec.u64Val x) :
    SymScalar.eval env (.var id .i64 false) = ⟨.i64, false, BitVec.ofNat 128 x.toNat⟩ := by
  dsimp only [SymScalar.eval]
  rw [hEnv]
  dsimp only [Spec.u64Val]
  rw [trunc_u64 x]

private theorem symVar_u8_eval (env : SymEnv) {id : Nat} {x : BitVec 8}
    (hEnv : env id = Spec.u8Val x) :
    SymScalar.eval env (.var id .i8 false) = ⟨.i8, false, BitVec.ofNat 128 x.toNat⟩ := by
  dsimp only [SymScalar.eval]
  rw [hEnv]
  dsimp only [Spec.u8Val]
  rw [trunc_u8 x]

private theorem cmpConst_sound {a : RelAssump} {env : SymEnv} (hA : assumpHolds a env)
    {op : BinOp} {l r : SymScalar} {res : Bool} (hC : cmpConst? a op l r = some res) :
    (SymBool.cmp op l r).eval env = res := by
  unfold cmpConst? at hC
  cases hSame : symVarEq l r with
  | true =>
    rw [hSame] at hC
    have hEq := symVarEq_sound hSame
    subst hEq
    dsimp only [SymBool.eval]
    cases op with
    | eq => cases hC; rw [cmp_eq_self (l.eval env)]
    | le => cases hC; rw [cmp_le_self (l.eval env)]
    | ge => cases hC; rw [cmp_ge_self (l.eval env)]
    | ne => cases hC; rw [cmp_ne_self (l.eval env)]
    | lt => cases hC; rw [cmp_lt_self (l.eval env)]
    | gt => cases hC; rw [cmp_gt_self (l.eval env)]
    | _ => cases hC
  | false =>
    rw [hSame] at hC
    cases a with
    | none => cases hC
    | var0LtVar1 =>
      let ⟨x, y, hE0, hE1, hLt⟩ := hA
      have h0Pos : 0 < y.toNat := Nat.lt_of_le_of_lt (Nat.zero_le x.toNat) hLt
      change (if isUnsignedVar 0 .i64 l && isUnsignedVar 1 .i64 r then cmpConstLtDir op
        else if isUnsignedVar 1 .i64 l && isUnsignedVar 0 .i64 r then cmpConstGtDir op
        else if isU64ZeroLit l && isUnsignedVar 1 .i64 r then cmpConstLtDir op
        else if isUnsignedVar 1 .i64 l && isU64ZeroLit r then cmpConstGtDir op
        else none) = some res at hC
      cases c01 : isUnsignedVar 0 .i64 l && isUnsignedVar 1 .i64 r with
      | true =>
        rw [c01] at hC
        have hl := isUnsignedVar_eval (bool_and_left c01)
        have hr := isUnsignedVar_eval (bool_and_right c01)
        subst hl hr
        dsimp only [SymBool.eval]
        rw [symVar_u64_eval env hE0, symVar_u64_eval env hE1]
        rw [cmpConstLtDir_sound hLt (decodeScalar_u64 x) (decodeScalar_u64 y) hC]
      | false =>
        rw [c01] at hC
        cases c10 : isUnsignedVar 1 .i64 l && isUnsignedVar 0 .i64 r with
        | true =>
          rw [c10] at hC
          have hl := isUnsignedVar_eval (bool_and_left c10)
          have hr := isUnsignedVar_eval (bool_and_right c10)
          subst hl hr
          dsimp only [SymBool.eval]
          rw [symVar_u64_eval env hE1, symVar_u64_eval env hE0]
          rw [cmpConstGtDir_sound hLt (decodeScalar_u64 x) (decodeScalar_u64 y) hC]
        | false =>
          rw [c10] at hC
          cases cZ1 : isU64ZeroLit l && isUnsignedVar 1 .i64 r with
          | true =>
            rw [cZ1] at hC
            have ⟨hlEv, hlDec⟩ := isU64ZeroLit_eval (bool_and_left cZ1) env
            rw [hlEv] at hlDec
            have hr := isUnsignedVar_eval (bool_and_right cZ1)
            subst hr
            dsimp only [SymBool.eval]
            rw [hlEv, symVar_u64_eval env hE1]
            rw [cmpConstLtDir_sound h0Pos hlDec (decodeScalar_u64 y) hC]
          | false =>
            rw [cZ1] at hC
            cases c1Z : isUnsignedVar 1 .i64 l && isU64ZeroLit r with
            | false => rw [c1Z] at hC; cases hC
            | true =>
              rw [c1Z] at hC
              have hl := isUnsignedVar_eval (bool_and_left c1Z)
              have ⟨hrEv, hrDec⟩ := isU64ZeroLit_eval (bool_and_right c1Z) env
              rw [hrEv] at hrDec
              subst hl
              dsimp only [SymBool.eval]
              rw [symVar_u64_eval env hE1, hrEv]
              rw [cmpConstGtDir_sound h0Pos hrDec (decodeScalar_u64 y) hC]
    | var1LtVar0 =>
      let ⟨x, y, hE0, hE1, hLt⟩ := hA
      have h0Pos : 0 < x.toNat := Nat.lt_of_le_of_lt (Nat.zero_le y.toNat) hLt
      change (if isUnsignedVar 1 .i64 l && isUnsignedVar 0 .i64 r then cmpConstLtDir op
        else if isUnsignedVar 0 .i64 l && isUnsignedVar 1 .i64 r then cmpConstGtDir op
        else if isU64ZeroLit l && isUnsignedVar 0 .i64 r then cmpConstLtDir op
        else if isUnsignedVar 0 .i64 l && isU64ZeroLit r then cmpConstGtDir op
        else none) = some res at hC
      cases c10 : isUnsignedVar 1 .i64 l && isUnsignedVar 0 .i64 r with
      | true =>
        rw [c10] at hC
        have hl := isUnsignedVar_eval (bool_and_left c10)
        have hr := isUnsignedVar_eval (bool_and_right c10)
        subst hl hr
        dsimp only [SymBool.eval]
        rw [symVar_u64_eval env hE1, symVar_u64_eval env hE0]
        rw [cmpConstLtDir_sound hLt (decodeScalar_u64 y) (decodeScalar_u64 x) hC]
      | false =>
        rw [c10] at hC
        cases c01 : isUnsignedVar 0 .i64 l && isUnsignedVar 1 .i64 r with
        | true =>
          rw [c01] at hC
          have hl := isUnsignedVar_eval (bool_and_left c01)
          have hr := isUnsignedVar_eval (bool_and_right c01)
          subst hl hr
          dsimp only [SymBool.eval]
          rw [symVar_u64_eval env hE0, symVar_u64_eval env hE1]
          rw [cmpConstGtDir_sound hLt (decodeScalar_u64 y) (decodeScalar_u64 x) hC]
        | false =>
          rw [c01] at hC
          cases cZ0 : isU64ZeroLit l && isUnsignedVar 0 .i64 r with
          | true =>
            rw [cZ0] at hC
            have ⟨hlEv, hlDec⟩ := isU64ZeroLit_eval (bool_and_left cZ0) env
            rw [hlEv] at hlDec
            have hr := isUnsignedVar_eval (bool_and_right cZ0)
            subst hr
            dsimp only [SymBool.eval]
            rw [hlEv, symVar_u64_eval env hE0]
            rw [cmpConstLtDir_sound h0Pos hlDec (decodeScalar_u64 x) hC]
          | false =>
            rw [cZ0] at hC
            cases c0Z : isUnsignedVar 0 .i64 l && isU64ZeroLit r with
            | false => rw [c0Z] at hC; cases hC
            | true =>
              rw [c0Z] at hC
              have hl := isUnsignedVar_eval (bool_and_left c0Z)
              have ⟨hrEv, hrDec⟩ := isU64ZeroLit_eval (bool_and_right c0Z) env
              rw [hrEv] at hrDec
              subst hl
              dsimp only [SymBool.eval]
              rw [symVar_u64_eval env hE0, hrEv]
              rw [cmpConstGtDir_sound h0Pos hrDec (decodeScalar_u64 x) hC]
    | var0U8Ge3 =>
      let ⟨t, hE0, hGe⟩ := hA
      change (if isUnsignedVar 0 .i8 l then _ else if isUnsignedVar 0 .i8 r then _ else none) = some res at hC
      cases cL : isUnsignedVar 0 .i8 l with
      | true =>
        rw [cL] at hC
        have hl := isUnsignedVar_eval cL
        subst hl
        cases hLit : smallU8LitVal? r with
        | none => rw [hLit] at hC; cases hC
        | some n =>
          rw [hLit] at hC
          have ⟨bits, hREv, hRDec, hN3⟩ := smallU8LitVal?_sound hLit env
          have hNLt : n < t.toNat := Nat.lt_of_lt_of_le hN3 hGe
          have hAll := cmp_ofNat_lt_eval hNLt bits (BitVec.ofNat 128 t.toNat) hRDec (decodeScalar_u8 t)
          dsimp only [SymBool.eval]
          rw [symVar_u8_eval env hE0, hREv]
          cases op with
          | eq => cases hC; rw [hAll.2.2.2 .eq (Or.inr (Or.inr rfl))]
          | ne => cases hC; rw [hAll.2.2.1 .ne (Or.inr (Or.inr rfl))]
          | _ => cases hC
      | false =>
        rw [cL] at hC
        cases cR : isUnsignedVar 0 .i8 r with
        | false => rw [cR] at hC; cases hC
        | true =>
          rw [cR] at hC
          have hr := isUnsignedVar_eval cR
          subst hr
          cases hLit : smallU8LitVal? l with
          | none => rw [hLit] at hC; cases hC
          | some n =>
            rw [hLit] at hC
            have ⟨bits, hLEv, hLDec, hN3⟩ := smallU8LitVal?_sound hLit env
            have hNLt : n < t.toNat := Nat.lt_of_lt_of_le hN3 hGe
            have hAll := cmp_ofNat_lt_eval hNLt bits (BitVec.ofNat 128 t.toNat) hLDec (decodeScalar_u8 t)
            dsimp only [SymBool.eval]
            rw [hLEv, symVar_u8_eval env hE0]
            cases op with
            | eq => cases hC; rw [hAll.2.1 .eq (Or.inr (Or.inr rfl))]
            | ne => cases hC; rw [hAll.1 .ne (Or.inr (Or.inr rfl))]
            | _ => cases hC

private noncomputable def symBoolConst? (a : RelAssump) : SymBool → Option Bool
  | .lit b => some b
  | .not x =>
    match symBoolConst? a x with
    | some b => some (!b)
    | none => none
  | .bin .bitAnd l r =>
    match symBoolConst? a l with
    | some false => some false
    | some true => symBoolConst? a r
    | none =>
      match symBoolConst? a r with
      | some false => some false
      | _ => none
  | .bin .bitOr l r =>
    match symBoolConst? a l with
    | some true => some true
    | some false => symBoolConst? a r
    | none =>
      match symBoolConst? a r with
      | some true => some true
      | _ => none
  | .cmp op l r => cmpConst? a op l r
  | _ => none

private theorem symBoolConst_sound {a : RelAssump} {env : SymEnv} (hA : assumpHolds a env) :
    ∀ {b : SymBool} {res : Bool}, symBoolConst? a b = some res → b.eval env = res
  | .lit b, _, h => by cases h; rfl
  | .var _, _, h => by cases h
  | .not x, res, h => by
    dsimp only [symBoolConst?] at h
    cases hx : symBoolConst? a x with
    | none => rw [hx] at h; cases h
    | some b =>
      rw [hx] at h
      cases h
      dsimp only [SymBool.eval]
      rw [symBoolConst_sound hA hx]
  | .cmp op l r, _, h => cmpConst_sound hA h
  | .bin op l r, res, h => by
    cases op with
    | bitAnd =>
      dsimp only [SymBool.eval]
      rw [evalBinOpComp_eq]
      dsimp only [evalBinOp, symBoolConst?] at h ⊢
      cases hl : symBoolConst? a l with
      | some lb =>
        rw [hl] at h
        cases lb with
        | false =>
          cases h
          rw [symBoolConst_sound hA hl]
          rfl
        | true =>
          rw [symBoolConst_sound hA hl, symBoolConst_sound hA h]
          rfl
      | none =>
        rw [hl] at h
        cases hr : symBoolConst? a r with
        | none => rw [hr] at h; cases h
        | some rb =>
          rw [hr] at h
          cases rb with
          | true => cases h
          | false =>
            cases h
            rw [symBoolConst_sound hA hr, Bool.and_false]
    | bitOr =>
      dsimp only [SymBool.eval]
      rw [evalBinOpComp_eq]
      dsimp only [evalBinOp, symBoolConst?] at h ⊢
      cases hl : symBoolConst? a l with
      | some lb =>
        rw [hl] at h
        cases lb with
        | true =>
          cases h
          rw [symBoolConst_sound hA hl]
          rfl
        | false =>
          rw [symBoolConst_sound hA hl, symBoolConst_sound hA h]
          rfl
      | none =>
        rw [hl] at h
        cases hr : symBoolConst? a r with
        | none => rw [hr] at h; cases h
        | some rb =>
          rw [hr] at h
          cases rb with
          | false => cases h
          | true =>
            cases h
            rw [symBoolConst_sound hA hr, Bool.or_true]
    | _ => cases h

private noncomputable def symBoolUnsat (a : RelAssump) (b : SymBool) : Bool :=
  match symBoolConst? a b with
  | some false => true
  | _ => false

private theorem symBoolUnsat_sound {a : RelAssump} {env : SymEnv} (hA : assumpHolds a env)
    {b : SymBool} (h : symBoolUnsat a b = true) : b.eval env = false := by
  unfold symBoolUnsat at h
  cases hc : symBoolConst? a b with
  | none => rw [hc] at h; cases h
  | some res =>
    rw [hc] at h
    cases res with
    | true => cases h
    | false => exact symBoolConst_sound hA hc

private noncomputable def symValMatchesExpected (a : RelAssump) (sv : SymVal) (expected : Val) : Bool :=
  match sv with
  | .conc v => valEqBool v expected
  | .bool sb =>
    match symBoolConst? a sb with
    | some b => valEqBool (.bool b) expected
    | none => false
  | .scalar (.lit sc) =>
    valEqBool (.scalar ⟨sc.width, sc.signed, truncateBitsComp sc.width sc.bits⟩) expected
  | _ => false

private theorem symValMatchesExpected_eval {a : RelAssump} {env : SymEnv} (hA : assumpHolds a env)
    {sv : SymVal} {expected : Val}
    (h : symValMatchesExpected a sv expected = true) :
    sv.eval env = expected := by
  cases sv with
  | conc v => exact valEqBool_sound h
  | bool sb =>
    dsimp only [symValMatchesExpected] at h
    cases hc : symBoolConst? a sb with
    | none => rw [hc] at h; cases h
    | some b =>
      rw [hc] at h
      dsimp only [SymVal.eval]
      rw [symBoolConst_sound hA hc]
      exact valEqBool_sound h
  | scalar ss =>
    cases ss with
    | lit sc => exact valEqBool_sound h
    | _ => cases h
  | pair _ _ => cases h

private noncomputable def leafSound (a : RelAssump) (expected : Val) (lf : SymProgLeaf) : Bool :=
  condsEmpty lf.conds && (symValMatchesExpected a lf.retVal expected || symBoolUnsat a lf.pathCond)

private noncomputable def allLeavesSound (a : RelAssump) (expected : Val) : List SymProgLeaf → Bool
  | [] => true
  | lf :: rest => leafSound a expected lf && allLeavesSound a expected rest

private theorem allLeavesSound_mem {a : RelAssump} {expected : Val} :
    ∀ {ps : List SymProgLeaf} {lf : SymProgLeaf},
      allLeavesSound a expected ps = true → lf ∈ ps → leafSound a expected lf = true
  | [], _, _, hMem => by cases hMem
  | p :: rest, lf, hAll, hMem => by
    change (leafSound a expected p && allLeavesSound a expected rest) = true at hAll
    cases hp : leafSound a expected p with
    | false => rw [hp] at hAll; cases hAll
    | true =>
      rw [hp] at hAll
      change allLeavesSound a expected rest = true at hAll
      cases hMem with
      | head _ => exact hp
      | tail _ hTail => exact allLeavesSound_mem hAll hTail

private noncomputable def progPathsSound (p : Program) (defId : DefId) (body : Body)
    (fuel : Nat) (a : RelAssump) (args : List SymVal) (expected : Val) : Bool :=
  match symProgRunPaths (entryProgForBody p defId) fuel
      (symProgEntry defId body args) false with
  | some ps => allLeavesSound a expected ps
  | none => false

private theorem returnsVal_of_progPathsSound {p : Program} {defId : DefId} {body : Body}
    (fuel : Nat) (a : RelAssump) {sArgs : List SymVal} {cArgs : List Val} {expected : Val}
    (hBody : Trusted.MirSemantics.getElem? p.bodies defId = some body)
    (hAdm : BodyStaticAdmitted p body = true)
    (env : SymEnv)
    (hA : assumpHolds a env)
    (hMap : sArgs.map (SymVal.eval env) = cArgs)
    (hValid : ValidEntryArgs body cArgs)
    (hOk : progPathsSound p defId body fuel a sArgs expected = true) :
    Spec.returnsVal p defId cArgs expected := by
  unfold progPathsSound at hOk
  cases hRun : symProgRunPaths (entryProgForBody p defId) fuel
      (symProgEntry defId body sArgs) false with
  | none => rw [hRun] at hOk; cases hOk
  | some ps =>
    rw [hRun] at hOk
    have hValidMapped : ValidEntryArgs body (sArgs.map (SymVal.eval env)) := by
      rw [hMap]
      exact hValid
    have hConds : ∀ lf, lf ∈ ps → lf.pathCond.eval env = true →
        condsHold env lf.conds = true := by
      intro lf hMem _
      have hLf := allLeavesSound_mem hOk hMem
      unfold leafSound at hLf
      cases hc : condsEmpty lf.conds with
      | false => rw [hc] at hLf; cases hLf
      | true => exact condsEmpty_sound hc
    let ⟨_, _, lf, hMem, hEv, hBeh⟩ :=
      symProgRunPaths_entry_behavior hBody hAdm env hValidMapped hRun hConds
    rw [hMap] at hBeh
    have hLf := allLeavesSound_mem hOk hMem
    unfold leafSound at hLf
    cases hc : condsEmpty lf.conds with
    | false => rw [hc] at hLf; cases hLf
    | true =>
      rw [hc] at hLf
      change (symValMatchesExpected a lf.retVal expected || symBoolUnsat a lf.pathCond) = true at hLf
      cases hm : symValMatchesExpected a lf.retVal expected with
      | true =>
        rw [symValMatchesExpected_eval hA hm] at hBeh
        exact hBeh
      | false =>
        rw [hm] at hLf
        change symBoolUnsat a lf.pathCond = true at hLf
        have hF := symBoolUnsat_sound hA hLf
        rw [hF] at hEv
        cases hEv

private theorem prop_b0_zero (last : BitVec 64) :
    Spec.returnsVal Captured.program 0 [Spec.u64Val last, Spec.u64Lit 0] (.bool false) := by
  let env : SymEnv := fun _ => Spec.u64Val last
  let args : List SymVal := [.scalar (.var 0 .i64 false), .conc (Spec.u64Lit 0)]
  have hArgs : args.map (SymVal.eval env) = [Spec.u64Val last, Spec.u64Lit 0] := by
    show [.scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 last.toNat)⟩, Spec.u64Lit 0] =
      [Spec.u64Val last, Spec.u64Lit 0]
    rw [trunc_u64]
    rfl
  have hValid : ValidEntryArgs Captured.body_0 [Spec.u64Val last, Spec.u64Lit 0] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 last,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_scalar_of_toNat_lt (by decide),
        checkArgsMatch_nil_iff.mpr rfl⟩⟩
  exact returnsVal_of_progPathsSound 64 .none rfl rfl env trivial hArgs hValid rfl

private theorem prop_b0_eq (g : BitVec 64) :
    Spec.returnsVal Captured.program 0 [Spec.u64Val g, Spec.u64Val g] (.bool false) := by
  let env : SymEnv := fun _ => Spec.u64Val g
  let args : List SymVal := [.scalar (.var 0 .i64 false), .scalar (.var 0 .i64 false)]
  have hArgs : args.map (SymVal.eval env) = [Spec.u64Val g, Spec.u64Val g] := by
    show [.scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 g.toNat)⟩,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 g.toNat)⟩] =
      [Spec.u64Val g, Spec.u64Val g]
    rw [trunc_u64]
    rfl
  have hValid : ValidEntryArgs Captured.body_0 [Spec.u64Val g, Spec.u64Val g] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 g,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 g,
        checkArgsMatch_nil_iff.mpr rfl⟩⟩
  exact returnsVal_of_progPathsSound 64 .none rfl rfl env trivial hArgs hValid rfl

private theorem prop_b0_lt (last gen : BitVec 64) (hLt : gen.toNat < last.toNat) :
    Spec.returnsVal Captured.program 0 [Spec.u64Val last, Spec.u64Val gen] (.bool false) := by
  let env : SymEnv := fun i => match i with | 0 => Spec.u64Val last | _ => Spec.u64Val gen
  let args : List SymVal := [.scalar (.var 0 .i64 false), .scalar (.var 1 .i64 false)]
  have hA : assumpHolds .var1LtVar0 env := ⟨last, gen, rfl, rfl, hLt⟩
  have hArgs : args.map (SymVal.eval env) = [Spec.u64Val last, Spec.u64Val gen] := by
    show [.scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 last.toNat)⟩,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 gen.toNat)⟩] =
      [Spec.u64Val last, Spec.u64Val gen]
    rw [trunc_u64 last, trunc_u64 gen]
    rfl
  have hValid : ValidEntryArgs Captured.body_0 [Spec.u64Val last, Spec.u64Val gen] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 last,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 gen,
        checkArgsMatch_nil_iff.mpr rfl⟩⟩
  exact returnsVal_of_progPathsSound 64 .var1LtVar0 rfl rfl env hA hArgs hValid rfl

private theorem prop_b0_gt (last gen : BitVec 64) (hLt : last.toNat < gen.toNat) :
    Spec.returnsVal Captured.program 0 [Spec.u64Val last, Spec.u64Val gen] (.bool true) := by
  let env : SymEnv := fun i => match i with | 0 => Spec.u64Val last | _ => Spec.u64Val gen
  let args : List SymVal := [.scalar (.var 0 .i64 false), .scalar (.var 1 .i64 false)]
  have hA : assumpHolds .var0LtVar1 env := ⟨last, gen, rfl, rfl, hLt⟩
  have hArgs : args.map (SymVal.eval env) = [Spec.u64Val last, Spec.u64Val gen] := by
    show [.scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 last.toNat)⟩,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 gen.toNat)⟩] =
      [Spec.u64Val last, Spec.u64Val gen]
    rw [trunc_u64 last, trunc_u64 gen]
    rfl
  have hValid : ValidEntryArgs Captured.body_0 [Spec.u64Val last, Spec.u64Val gen] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 last,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 gen,
        checkArgsMatch_nil_iff.mpr rfl⟩⟩
  exact returnsVal_of_progPathsSound 64 .var0LtVar1 rfl rfl env hA hArgs hValid rfl

private theorem prop_b1_unseen (seen estop : BitVec 64) :
    Spec.returnsVal Captured.program 1 [.bool false, Spec.u64Val seen, Spec.u64Val estop] (.bool true) := by
  let env : SymEnv := fun i => match i with | 0 => Spec.u64Val seen | _ => Spec.u64Val estop
  let args : List SymVal :=
    [.conc (.bool false), .scalar (.var 0 .i64 false), .scalar (.var 1 .i64 false)]
  have hArgs : args.map (SymVal.eval env) =
      [.bool false, Spec.u64Val seen, Spec.u64Val estop] := by
    show [.bool false,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 seen.toNat)⟩,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 estop.toNat)⟩] =
      [.bool false, Spec.u64Val seen, Spec.u64Val estop]
    rw [trunc_u64 seen, trunc_u64 estop]
    rfl
  have hValid : ValidEntryArgs Captured.body_1 [.bool false, Spec.u64Val seen, Spec.u64Val estop] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨false, rfl⟩,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 seen,
        checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 estop,
          checkArgsMatch_nil_iff.mpr rfl⟩⟩⟩
  exact returnsVal_of_progPathsSound 64 .none rfl rfl env trivial hArgs hValid rfl

private theorem prop_b1_eq (e : BitVec 64) :
    Spec.returnsVal Captured.program 1 [.bool true, Spec.u64Val e, Spec.u64Val e] (.bool false) := by
  let env : SymEnv := fun _ => Spec.u64Val e
  let args : List SymVal :=
    [.conc (.bool true), .scalar (.var 0 .i64 false), .scalar (.var 0 .i64 false)]
  have hArgs : args.map (SymVal.eval env) = [.bool true, Spec.u64Val e, Spec.u64Val e] := by
    show [.bool true,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 e.toNat)⟩,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 e.toNat)⟩] =
      [.bool true, Spec.u64Val e, Spec.u64Val e]
    rw [trunc_u64]
    rfl
  have hValid : ValidEntryArgs Captured.body_1 [.bool true, Spec.u64Val e, Spec.u64Val e] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨true, rfl⟩,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 e,
        checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 e,
          checkArgsMatch_nil_iff.mpr rfl⟩⟩⟩
  exact returnsVal_of_progPathsSound 64 .none rfl rfl env trivial hArgs hValid rfl

private theorem prop_b1_lt (seen estop : BitVec 64) (hLt : estop.toNat < seen.toNat) :
    Spec.returnsVal Captured.program 1 [.bool true, Spec.u64Val seen, Spec.u64Val estop] (.bool false) := by
  let env : SymEnv := fun i => match i with | 0 => Spec.u64Val seen | _ => Spec.u64Val estop
  let args : List SymVal :=
    [.conc (.bool true), .scalar (.var 0 .i64 false), .scalar (.var 1 .i64 false)]
  have hA : assumpHolds .var1LtVar0 env := ⟨seen, estop, rfl, rfl, hLt⟩
  have hArgs : args.map (SymVal.eval env) =
      [.bool true, Spec.u64Val seen, Spec.u64Val estop] := by
    show [.bool true,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 seen.toNat)⟩,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 estop.toNat)⟩] =
      [.bool true, Spec.u64Val seen, Spec.u64Val estop]
    rw [trunc_u64 seen, trunc_u64 estop]
    rfl
  have hValid : ValidEntryArgs Captured.body_1 [.bool true, Spec.u64Val seen, Spec.u64Val estop] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨true, rfl⟩,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 seen,
        checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 estop,
          checkArgsMatch_nil_iff.mpr rfl⟩⟩⟩
  exact returnsVal_of_progPathsSound 64 .var1LtVar0 rfl rfl env hA hArgs hValid rfl

private theorem prop_b1_gt (seen estop : BitVec 64) (hLt : seen.toNat < estop.toNat) :
    Spec.returnsVal Captured.program 1 [.bool true, Spec.u64Val seen, Spec.u64Val estop] (.bool true) := by
  let env : SymEnv := fun i => match i with | 0 => Spec.u64Val seen | _ => Spec.u64Val estop
  let args : List SymVal :=
    [.conc (.bool true), .scalar (.var 0 .i64 false), .scalar (.var 1 .i64 false)]
  have hA : assumpHolds .var0LtVar1 env := ⟨seen, estop, rfl, rfl, hLt⟩
  have hArgs : args.map (SymVal.eval env) =
      [.bool true, Spec.u64Val seen, Spec.u64Val estop] := by
    show [.bool true,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 seen.toNat)⟩,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 estop.toNat)⟩] =
      [.bool true, Spec.u64Val seen, Spec.u64Val estop]
    rw [trunc_u64 seen, trunc_u64 estop]
    rfl
  have hValid : ValidEntryArgs Captured.body_1 [.bool true, Spec.u64Val seen, Spec.u64Val estop] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨true, rfl⟩,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 seen,
        checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 estop,
          checkArgsMatch_nil_iff.mpr rfl⟩⟩⟩
  exact returnsVal_of_progPathsSound 64 .var0LtVar1 rfl rfl env hA hArgs hValid rfl

private theorem prop_b2_unseen (seen estop : BitVec 64) (sa hold act : Bool) :
    Spec.returnsVal Captured.program 2
      [.bool false, Spec.u64Val seen, .bool sa, .bool hold, .bool act, Spec.u64Val estop]
      (.bool true) := by
  let env : SymEnv := fun i => match i with | 0 => Spec.u64Val seen | _ => Spec.u64Val estop
  let args : List SymVal :=
    [ .conc (.bool false), .scalar (.var 0 .i64 false),
      .conc (.bool sa), .conc (.bool hold), .conc (.bool act),
      .scalar (.var 1 .i64 false) ]
  have hArgs : args.map (SymVal.eval env) =
      [.bool false, Spec.u64Val seen, .bool sa, .bool hold, .bool act, Spec.u64Val estop] := by
    show [.bool false,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 seen.toNat)⟩,
          .bool sa, .bool hold, .bool act,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 estop.toNat)⟩] =
      [.bool false, Spec.u64Val seen, .bool sa, .bool hold, .bool act, Spec.u64Val estop]
    rw [trunc_u64 seen, trunc_u64 estop]
    rfl
  have hValid : ValidEntryArgs Captured.body_2
      [.bool false, Spec.u64Val seen, .bool sa, .bool hold, .bool act, Spec.u64Val estop] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨false, rfl⟩,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 seen,
        checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨sa, rfl⟩,
          checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨hold, rfl⟩,
            checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨act, rfl⟩,
              checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 estop,
                checkArgsMatch_nil_iff.mpr rfl⟩⟩⟩⟩⟩⟩
  exact returnsVal_of_progPathsSound 64 .none rfl rfl env trivial hArgs hValid rfl

private theorem prop_b2_eq_bool (e : BitVec 64) (sa hold act : Bool)
    (hOk : progPathsSound Captured.program 2 Captured.body_2 64 .none
      [ .conc (.bool true), .scalar (.var 0 .i64 false),
        .conc (.bool sa), .conc (.bool hold), .conc (.bool act),
        .scalar (.var 0 .i64 false) ]
      (.bool (act && sa && !hold)) = true) :
    Spec.returnsVal Captured.program 2
      [.bool true, Spec.u64Val e, .bool sa, .bool hold, .bool act, Spec.u64Val e]
      (.bool (act && sa && !hold)) := by
  let env : SymEnv := fun _ => Spec.u64Val e
  let args : List SymVal :=
    [ .conc (.bool true), .scalar (.var 0 .i64 false),
      .conc (.bool sa), .conc (.bool hold), .conc (.bool act),
      .scalar (.var 0 .i64 false) ]
  have hArgs : args.map (SymVal.eval env) =
      [.bool true, Spec.u64Val e, .bool sa, .bool hold, .bool act, Spec.u64Val e] := by
    show [.bool true,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 e.toNat)⟩,
          .bool sa, .bool hold, .bool act,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 e.toNat)⟩] =
      [.bool true, Spec.u64Val e, .bool sa, .bool hold, .bool act, Spec.u64Val e]
    rw [trunc_u64]
    rfl
  have hValid : ValidEntryArgs Captured.body_2
      [.bool true, Spec.u64Val e, .bool sa, .bool hold, .bool act, Spec.u64Val e] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨true, rfl⟩,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 e,
        checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨sa, rfl⟩,
          checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨hold, rfl⟩,
            checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨act, rfl⟩,
              checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 e,
                checkArgsMatch_nil_iff.mpr rfl⟩⟩⟩⟩⟩⟩
  exact returnsVal_of_progPathsSound 64 .none rfl rfl env trivial hArgs hValid hOk

private theorem prop_b2_eq (e : BitVec 64) (sa hold act : Bool) :
    Spec.returnsVal Captured.program 2
      [.bool true, Spec.u64Val e, .bool sa, .bool hold, .bool act, Spec.u64Val e]
      (.bool (act && sa && !hold)) := by
  cases sa <;> cases hold <;> cases act <;> exact prop_b2_eq_bool e _ _ _ rfl

private theorem prop_b2_rel (seen estop : BitVec 64) (sa hold act : Bool)
    (a : RelAssump) (expected : Bool)
    (hA : assumpHolds a (fun i => match i with | 0 => Spec.u64Val seen | _ => Spec.u64Val estop))
    (hOk : progPathsSound Captured.program 2 Captured.body_2 64 a
      [ .conc (.bool true), .scalar (.var 0 .i64 false),
        .conc (.bool sa), .conc (.bool hold), .conc (.bool act),
        .scalar (.var 1 .i64 false) ]
      (.bool expected) = true) :
    Spec.returnsVal Captured.program 2
      [.bool true, Spec.u64Val seen, .bool sa, .bool hold, .bool act, Spec.u64Val estop]
      (.bool expected) := by
  let env : SymEnv := fun i => match i with | 0 => Spec.u64Val seen | _ => Spec.u64Val estop
  let args : List SymVal :=
    [ .conc (.bool true), .scalar (.var 0 .i64 false),
      .conc (.bool sa), .conc (.bool hold), .conc (.bool act),
      .scalar (.var 1 .i64 false) ]
  have hArgs : args.map (SymVal.eval env) =
      [.bool true, Spec.u64Val seen, .bool sa, .bool hold, .bool act, Spec.u64Val estop] := by
    show [.bool true,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 seen.toNat)⟩,
          .bool sa, .bool hold, .bool act,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 estop.toNat)⟩] =
      [.bool true, Spec.u64Val seen, .bool sa, .bool hold, .bool act, Spec.u64Val estop]
    rw [trunc_u64 seen, trunc_u64 estop]
    rfl
  have hValid : ValidEntryArgs Captured.body_2
      [.bool true, Spec.u64Val seen, .bool sa, .bool hold, .bool act, Spec.u64Val estop] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨true, rfl⟩,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 seen,
        checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨sa, rfl⟩,
          checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨hold, rfl⟩,
            checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨act, rfl⟩,
              checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 estop,
                checkArgsMatch_nil_iff.mpr rfl⟩⟩⟩⟩⟩⟩
  exact returnsVal_of_progPathsSound 64 a rfl rfl env hA hArgs hValid hOk

private theorem prop_b2_lt (seen estop : BitVec 64) (sa hold act : Bool)
    (hLt : estop.toNat < seen.toNat) :
    Spec.returnsVal Captured.program 2
      [.bool true, Spec.u64Val seen, .bool sa, .bool hold, .bool act, Spec.u64Val estop]
      (.bool false) := by
  cases sa <;> cases hold <;> cases act <;>
    exact prop_b2_rel seen estop _ _ _ .var1LtVar0 false ⟨seen, estop, rfl, rfl, hLt⟩ rfl

private theorem prop_b2_gt (seen estop : BitVec 64) (sa hold act : Bool)
    (hLt : seen.toNat < estop.toNat) :
    Spec.returnsVal Captured.program 2
      [.bool true, Spec.u64Val seen, .bool sa, .bool hold, .bool act, Spec.u64Val estop]
      (.bool true) := by
  cases sa <;> cases hold <;> cases act <;>
    exact prop_b2_rel seen estop _ _ _ .var0LtVar1 true ⟨seen, estop, rfl, rfl, hLt⟩ rfl

private theorem prop_b3_fixed (tag expected : Nat) (hTag : tag < 256)
    (hold obs : BitVec 64)
    (hOk : progPathsSound Captured.program 3 Captured.body_3 64 .none
      [.conc (Spec.u8Lit tag), .scalar (.var 0 .i64 false), .scalar (.var 1 .i64 false)]
      (Spec.u8Lit expected) = true) :
    Spec.returnsVal Captured.program 3
      [Spec.u8Lit tag, Spec.u64Val hold, Spec.u64Val obs] (Spec.u8Lit expected) := by
  let env : SymEnv := fun i => match i with | 0 => Spec.u64Val hold | _ => Spec.u64Val obs
  let args : List SymVal :=
    [.conc (Spec.u8Lit tag), .scalar (.var 0 .i64 false), .scalar (.var 1 .i64 false)]
  have hArgs : args.map (SymVal.eval env) =
      [Spec.u8Lit tag, Spec.u64Val hold, Spec.u64Val obs] := by
    show [Spec.u8Lit tag,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 hold.toNat)⟩,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 obs.toNat)⟩] =
      [Spec.u8Lit tag, Spec.u64Val hold, Spec.u64Val obs]
    rw [trunc_u64 hold, trunc_u64 obs]
    rfl
  have hTagVal : checkVal (Spec.u8Lit tag) (.int .i8 false) = true := by
    have hBits : (BitVec.ofNat 128 tag).toNat < intWidthModulus .i8 := by
      rw [bv_toNat_ofNat]
      have hMod : tag < Nat.pow 2 128 := Nat.lt_trans hTag (by decide)
      rw [Anneal.AiPcc.nat_mod_eq_of_lt hMod]
      exact hTag
    exact checkVal_scalar_of_toNat_lt hBits
  have hValid : ValidEntryArgs Captured.body_3 [Spec.u8Lit tag, Spec.u64Val hold, Spec.u64Val obs] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, hTagVal,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 hold,
        checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 obs,
          checkArgsMatch_nil_iff.mpr rfl⟩⟩⟩
  exact returnsVal_of_progPathsSound 64 .none rfl rfl env trivial hArgs hValid hOk

private theorem prop_b3_pause_eq (e : BitVec 64) :
    Spec.returnsVal Captured.program 3 [Spec.u8Lit 2, Spec.u64Val e, Spec.u64Val e] (Spec.u8Lit 3) := by
  let env : SymEnv := fun _ => Spec.u64Val e
  let args : List SymVal :=
    [.conc (Spec.u8Lit 2), .scalar (.var 0 .i64 false), .scalar (.var 0 .i64 false)]
  have hArgs : args.map (SymVal.eval env) = [Spec.u8Lit 2, Spec.u64Val e, Spec.u64Val e] := by
    show [Spec.u8Lit 2,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 e.toNat)⟩,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 e.toNat)⟩] =
      [Spec.u8Lit 2, Spec.u64Val e, Spec.u64Val e]
    rw [trunc_u64]
    rfl
  have hValid : ValidEntryArgs Captured.body_3 [Spec.u8Lit 2, Spec.u64Val e, Spec.u64Val e] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_scalar_of_toNat_lt (by decide),
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 e,
        checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 e,
          checkArgsMatch_nil_iff.mpr rfl⟩⟩⟩
  exact returnsVal_of_progPathsSound 64 .none rfl rfl env trivial hArgs hValid rfl

private theorem prop_b3_pause_rel (hold obs : BitVec 64) (a : RelAssump) (expected : Nat)
    (hA : assumpHolds a (fun i => match i with | 0 => Spec.u64Val hold | _ => Spec.u64Val obs))
    (hOk : progPathsSound Captured.program 3 Captured.body_3 64 a
      [.conc (Spec.u8Lit 2), .scalar (.var 0 .i64 false), .scalar (.var 1 .i64 false)]
      (Spec.u8Lit expected) = true) :
    Spec.returnsVal Captured.program 3 [Spec.u8Lit 2, Spec.u64Val hold, Spec.u64Val obs] (Spec.u8Lit expected) := by
  let env : SymEnv := fun i => match i with | 0 => Spec.u64Val hold | _ => Spec.u64Val obs
  let args : List SymVal :=
    [.conc (Spec.u8Lit 2), .scalar (.var 0 .i64 false), .scalar (.var 1 .i64 false)]
  have hArgs : args.map (SymVal.eval env) =
      [Spec.u8Lit 2, Spec.u64Val hold, Spec.u64Val obs] := by
    show [Spec.u8Lit 2,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 hold.toNat)⟩,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 obs.toNat)⟩] =
      [Spec.u8Lit 2, Spec.u64Val hold, Spec.u64Val obs]
    rw [trunc_u64 hold, trunc_u64 obs]
    rfl
  have hValid : ValidEntryArgs Captured.body_3 [Spec.u8Lit 2, Spec.u64Val hold, Spec.u64Val obs] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_scalar_of_toNat_lt (by decide),
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 hold,
        checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 obs,
          checkArgsMatch_nil_iff.mpr rfl⟩⟩⟩
  exact returnsVal_of_progPathsSound 64 a rfl rfl env hA hArgs hValid hOk

private theorem prop_b3_pause_lt (hold obs : BitVec 64) (hLt : obs.toNat < hold.toNat) :
    Spec.returnsVal Captured.program 3 [Spec.u8Lit 2, Spec.u64Val hold, Spec.u64Val obs] (Spec.u8Lit 3) :=
  prop_b3_pause_rel hold obs .var1LtVar0 3 ⟨hold, obs, rfl, rfl, hLt⟩ rfl

private theorem prop_b3_pause_gt (hold obs : BitVec 64) (hLt : hold.toNat < obs.toNat) :
    Spec.returnsVal Captured.program 3 [Spec.u8Lit 2, Spec.u64Val hold, Spec.u64Val obs] (Spec.u8Lit 0) :=
  prop_b3_pause_rel hold obs .var0LtVar1 0 ⟨hold, obs, rfl, rfl, hLt⟩ rfl

private theorem prop_b3_other (tag : BitVec 8) (hold obs : BitVec 64) (hGe : 3 ≤ tag.toNat) :
    Spec.returnsVal Captured.program 3 [Spec.u8Val tag, Spec.u64Val hold, Spec.u64Val obs] (Spec.u8Lit 1) := by
  let env : SymEnv := fun i =>
    match i with
    | 0 => Spec.u8Val tag
    | 1 => Spec.u64Val hold
    | _ => Spec.u64Val obs
  let args : List SymVal :=
    [.scalar (.var 0 .i8 false), .scalar (.var 1 .i64 false), .scalar (.var 2 .i64 false)]
  have hA : assumpHolds .var0U8Ge3 env := ⟨tag, rfl, hGe⟩
  have hArgs : args.map (SymVal.eval env) =
      [Spec.u8Val tag, Spec.u64Val hold, Spec.u64Val obs] := by
    show [.scalar ⟨.i8, false, truncateBitsComp .i8 (BitVec.ofNat 128 tag.toNat)⟩,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 hold.toNat)⟩,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 obs.toNat)⟩] =
      [Spec.u8Val tag, Spec.u64Val hold, Spec.u64Val obs]
    rw [trunc_u8 tag, trunc_u64 hold, trunc_u64 obs]
    rfl
  have hValid : ValidEntryArgs Captured.body_3 [Spec.u8Val tag, Spec.u64Val hold, Spec.u64Val obs] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u8 tag,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 hold,
        checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 obs,
          checkArgsMatch_nil_iff.mpr rfl⟩⟩⟩
  exact returnsVal_of_progPathsSound 64 .var0U8Ge3 rfl rfl env hA hArgs hValid rfl

public theorem verify : Expected.claim := by
  refine ⟨rfl, rfl, rfl, rfl, rfl, rfl, ?_, ?_⟩
  · have hAll : BodiesVerified Captured.program Spec.specs 0 Captured.program.bodies :=
      ⟨body0_verified, body1_verified, body2_verified, body3_verified, True.intro⟩
    intro defId body found
    have hSub := bodiesVerified_getElem hAll defId body found
    rw [Nat.zero_add] at hSub
    exact hSub
  · refine ⟨rfl, prop_b0_zero, prop_b0_eq, prop_b0_lt, prop_b0_gt,
      prop_b1_unseen, prop_b1_eq, prop_b1_lt, prop_b1_gt,
      prop_b2_unseen, prop_b2_eq, prop_b2_lt, prop_b2_gt,
      fun hold obs => prop_b3_fixed 0 1 (by decide) hold obs rfl,
      fun hold obs => prop_b3_fixed 1 2 (by decide) hold obs rfl,
      prop_b3_pause_eq, prop_b3_pause_lt, prop_b3_pause_gt, prop_b3_other⟩

end Proof
