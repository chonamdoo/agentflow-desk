module
prelude
public import Expected
import Anneal.InitLemmas
import Anneal.AiPcc.MirPcc
import Anneal.MirSymExec
import Anneal.MirSymExec.SymTree
import Anneal.MirSymExecCall
import Anneal.MirWp
import Init.Omega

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

private theorem trunc_u64 (a : BitVec 64) :
    truncateBitsComp .i64 (BitVec.ofNat 128 a.toNat) = BitVec.ofNat 128 a.toNat :=
  truncateBitsComp_bitVec_of_lt a (by decide)

private theorem body0_verified :
    BodyVerified Captured.program 0 Captured.body_0
      (Spec.specs.safety Captured.body_0.identity) :=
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

private theorem decide_congr {P Q : Prop} [Decidable P] [Decidable Q] (h : P ↔ Q) :
    decide P = decide Q := by
  cases hQ : decide Q with
  | true => exact decide_eq_true (h.2 (of_decide_eq_true hQ))
  | false => exact decide_eq_false (fun hp => of_decide_eq_false hQ (h.1 hp))

private theorem decode_nat64 {n : Nat} (h : n < intWidthModulus .i64) :
    decodeScalar ⟨.i64, false, BitVec.ofNat 128 n⟩ = Int.ofNat n := by
  have hb : (BitVec.ofNat 128 n).toNat = n :=
    bv_toNat_ofNat_of_lt (Nat.lt_trans h (by decide))
  rw [decodeScalar_unsigned_of_lt (by rw [hb]; exact h), hb]

private theorem eval_var64 {env : SymEnv} {i : Nat} {x : BitVec 64}
    (h : env i = Spec.u64Val x) :
    SymScalar.eval env (.var i .i64 false) = ⟨.i64, false, BitVec.ofNat 128 x.toNat⟩ := by
  dsimp only [SymScalar.eval]
  rw [h]
  dsimp only [Spec.u64Val]
  rw [trunc_u64 x]

private theorem cmp_u64 {env : SymEnv} {a b : SymScalar} {x y : Nat}
    (ha : a.eval env = ⟨.i64, false, BitVec.ofNat 128 x⟩)
    (hb : b.eval env = ⟨.i64, false, BitVec.ofNat 128 y⟩)
    (hx : x < intWidthModulus .i64) (hy : y < intWidthModulus .i64) :
    ((SymBool.cmp .lt a b).eval env = decide (x < y)) ∧
    ((SymBool.cmp .le a b).eval env = decide (x ≤ y)) ∧
    ((SymBool.cmp .gt a b).eval env = decide (y < x)) ∧
    ((SymBool.cmp .ge a b).eval env = decide (y ≤ x)) := by
  have hcmp := evalBinOp_cmp_eq .i64 false (BitVec.ofNat 128 x) (BitVec.ofNat 128 y)
  rw [decode_nat64 hx, decode_nat64 hy] at hcmp
  refine ⟨?_, ?_, ?_, ?_⟩
  · dsimp only [SymBool.eval]
    rw [ha, hb, evalBinOpComp_eq, hcmp.2.2.1]
    exact decide_congr (int_ofNat_lt_iff x y)
  · dsimp only [SymBool.eval]
    rw [ha, hb, evalBinOpComp_eq, hcmp.2.2.2.1]
    exact decide_congr (int_ofNat_le_iff x y)
  · dsimp only [SymBool.eval]
    rw [ha, hb, evalBinOpComp_eq, hcmp.2.2.2.2.1]
    exact decide_congr (int_ofNat_lt_iff y x)
  · dsimp only [SymBool.eval]
    rw [ha, hb, evalBinOpComp_eq, hcmp.2.2.2.2.2]
    exact decide_congr (int_ofNat_le_iff y x)

private theorem sub_u64 {a b : Nat} (ha : a < intWidthModulus .i64) (hb : b < intWidthModulus .i64)
    (hle : b ≤ a) :
    evalBinOp .sub (.scalar ⟨.i64, false, BitVec.ofNat 128 a⟩)
      (.scalar ⟨.i64, false, BitVec.ofNat 128 b⟩) =
      .ok (.scalar ⟨.i64, false, BitVec.ofNat 128 (a - b)⟩) := by
  have h1 : (BitVec.ofNat 128 a).toNat < intWidthModulus .i64 := by
    rw [bv_toNat_ofNat_of_lt (Nat.lt_trans ha (by decide))]; exact ha
  have h2 : (BitVec.ofNat 128 b).toNat < intWidthModulus .i64 := by
    rw [bv_toNat_ofNat_of_lt (Nat.lt_trans hb (by decide))]; exact hb
  rw [evalBinOp_sub_unsigned_eq .i64 h1 h2,
    bv_toNat_ofNat_of_lt (Nat.lt_trans ha (by decide)),
    bv_toNat_ofNat_of_lt (Nat.lt_trans hb (by decide))]
  have hM : a + (intWidthModulus .i64 - b) = (a - b) + intWidthModulus .i64 := by omega
  rw [hM, Anneal.InitLemmas.nat_add_mod_self_right,
    Anneal.InitLemmas.nat_mod_eq_of_lt (Nat.lt_of_le_of_lt (Nat.sub_le a b) ha)]

private theorem eval_sub_u64 {env : SymEnv} {a b : SymScalar} {x y : Nat}
    (ha : a.eval env = ⟨.i64, false, BitVec.ofNat 128 x⟩)
    (hb : b.eval env = ⟨.i64, false, BitVec.ofNat 128 y⟩)
    (hx : x < intWidthModulus .i64) (hy : y < intWidthModulus .i64) (hle : y ≤ x) :
    (SymScalar.binOp .sub a b).eval env = ⟨.i64, false, BitVec.ofNat 128 (x - y)⟩ := by
  dsimp only [SymScalar.eval]
  rw [ha, hb, evalBinOpComp_eq, sub_u64 hx hy hle]

private theorem eval_not {env : SymEnv} {a : SymBool} :
    (SymBool.not a).eval env = !(a.eval env) := rfl

private theorem eval_and {env : SymEnv} {a b : SymBool} :
    (SymBool.bin .bitAnd a b).eval env = (a.eval env && b.eval env) := by
  dsimp only [SymBool.eval]
  rw [evalBinOpComp_eq]
  rfl

private theorem eval_beq {env : SymEnv} {a b : SymBool} :
    (SymBool.bin .eq a b).eval env = (a.eval env == b.eval env) := by
  dsimp only [SymBool.eval]
  rw [evalBinOpComp_eq]
  rfl

private theorem eval_var_bool {env : SymEnv} {i : Nat} {b : Bool} (h : env i = .bool b) :
    (SymBool.var i).eval env = b := by
  dsimp only [SymBool.eval]
  rw [h]

private noncomputable def leavesOk (env : SymEnv) (E : Val) : List SymProgLeaf → Prop
  | [] => True
  | lf :: rest =>
    (condsEmpty lf.conds = true ∧ (lf.pathCond.eval env = true → lf.retVal.eval env = E)) ∧
      leavesOk env E rest

private theorem leavesOk_cons {env : SymEnv} {E : Val} {lf : SymProgLeaf} {rest : List SymProgLeaf}
    (h1 : condsEmpty lf.conds = true)
    (h2 : lf.pathCond.eval env = true → lf.retVal.eval env = E)
    (h3 : leavesOk env E rest) : leavesOk env E (lf :: rest) :=
  ⟨⟨h1, h2⟩, h3⟩

private theorem leavesOk_mem {env : SymEnv} {E : Val} :
    ∀ {ps : List SymProgLeaf} {lf : SymProgLeaf},
      leavesOk env E ps → lf ∈ ps →
      condsEmpty lf.conds = true ∧ (lf.pathCond.eval env = true → lf.retVal.eval env = E)
  | [], _, _, hMem => by cases hMem
  | _ :: rest, lf, h, hMem => by
    cases hMem with
    | head _ => exact h.1
    | tail _ hTail => exact leavesOk_mem h.2 hTail

private theorem returnsVal_of_leaves {p : Program} {defId : DefId} {body : Body}
    (fuel : Nat) {sArgs : List SymVal} {cArgs : List Val} {E : Val} {ps : List SymProgLeaf}
    (hBody : Trusted.MirSemantics.getElem? p.bodies defId = some body)
    (hAdm : BodyStaticAdmitted p body = true)
    (env : SymEnv)
    (hMap : sArgs.map (SymVal.eval env) = cArgs)
    (hValid : ValidEntryArgs body cArgs)
    (hRun : symProgRunPaths (entryProgForBody p defId) fuel
      (symProgEntry defId body sArgs) false = some ps)
    (hLeaves : leavesOk env E ps) :
    Spec.returnsVal p defId cArgs E := by
  have hValidMapped : ValidEntryArgs body (sArgs.map (SymVal.eval env)) := by
    rw [hMap]
    exact hValid
  have hConds : ∀ lf, lf ∈ ps → lf.pathCond.eval env = true →
      condsHold env lf.conds = true := fun lf hMem _ =>
    condsEmpty_sound (leavesOk_mem hLeaves hMem).1
  let ⟨_, _, lf, hMem, hEv, hBeh⟩ :=
    symProgRunPaths_entry_behavior hBody hAdm env hValidMapped hRun hConds
  rw [hMap] at hBeh
  rw [(leavesOk_mem hLeaves hMem).2 hEv] at hBeh
  exact hBeh

private noncomputable def b0Leaves : List SymProgLeaf :=
  [ ⟨.bin .bitAnd (.not (.cmp .gt (.var 0 .i64 false) (.var 3 .i64 false))) (.not (.var 2)),
      .scalar (.lit ⟨.i8, false, BitVec.ofNat 128 0⟩), []⟩,
    ⟨.bin .bitAnd
        (.bin .bitAnd (.not (.cmp .gt (.var 0 .i64 false) (.var 3 .i64 false))) (.var 2))
        (.not (.cmp .gt (.var 1 .i64 false) (.var 3 .i64 false))),
      .scalar (.lit ⟨.i8, false, BitVec.ofNat 128 0⟩), []⟩,
    ⟨.bin .bitAnd
        (.bin .bitAnd (.not (.cmp .gt (.var 0 .i64 false) (.var 3 .i64 false))) (.var 2))
        (.cmp .gt (.var 1 .i64 false) (.var 3 .i64 false)),
      .scalar (.lit ⟨.i8, false, BitVec.ofNat 128 1⟩), []⟩,
    ⟨.cmp .gt (.var 0 .i64 false) (.var 3 .i64 false),
      .scalar (.lit ⟨.i8, false, BitVec.ofNat 128 1⟩), []⟩ ]

private theorem b0_core1 (p q h : Bool) :
    (!p && !h) = true → Spec.u8Lit 0 = Spec.u8Lit (cond (p || (h && q)) 1 0) := by
  cases p <;> cases q <;> cases h <;> first | (intro _; rfl) | (intro hpc; cases hpc)

private theorem b0_core2 (p q h : Bool) :
    ((!p && h) && !q) = true → Spec.u8Lit 0 = Spec.u8Lit (cond (p || (h && q)) 1 0) := by
  cases p <;> cases q <;> cases h <;> first | (intro _; rfl) | (intro hpc; cases hpc)

private theorem b0_core3 (p q h : Bool) :
    ((!p && h) && q) = true → Spec.u8Lit 1 = Spec.u8Lit (cond (p || (h && q)) 1 0) := by
  cases p <;> cases q <;> cases h <;> first | (intro _; rfl) | (intro hpc; cases hpc)

private theorem b0_core4 (p q h : Bool) :
    p = true → Spec.u8Lit 1 = Spec.u8Lit (cond (p || (h && q)) 1 0) := by
  cases p <;> cases q <;> cases h <;> first | (intro _; rfl) | (intro hpc; cases hpc)

private theorem prop_b0 (line lineEnd lineCount : BitVec 64) (hasEnd : Bool) :
    Spec.returnsVal Captured.program 0
      [Spec.u64Val line, Spec.u64Val lineEnd, .bool hasEnd, Spec.u64Val lineCount]
      (Spec.u8Lit (Spec.lineRangeExpected line lineEnd lineCount hasEnd)) := by
  let env : SymEnv := fun i =>
    match i with
    | 0 => Spec.u64Val line
    | 1 => Spec.u64Val lineEnd
    | 2 => .bool hasEnd
    | _ => Spec.u64Val lineCount
  have hArgs : [SymVal.scalar (.var 0 .i64 false), .scalar (.var 1 .i64 false),
      .bool (.var 2), .scalar (.var 3 .i64 false)].map (SymVal.eval env) =
      [Spec.u64Val line, Spec.u64Val lineEnd, .bool hasEnd, Spec.u64Val lineCount] := by
    show [.scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 line.toNat)⟩,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 lineEnd.toNat)⟩,
          .bool hasEnd,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 lineCount.toNat)⟩] =
      [Spec.u64Val line, Spec.u64Val lineEnd, .bool hasEnd, Spec.u64Val lineCount]
    rw [trunc_u64 line, trunc_u64 lineEnd, trunc_u64 lineCount]
    rfl
  have hValid : ValidEntryArgs Captured.body_0
      [Spec.u64Val line, Spec.u64Val lineEnd, .bool hasEnd, Spec.u64Val lineCount] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 line,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 lineEnd,
        checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨hasEnd, rfl⟩,
          checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 lineCount,
            checkArgsMatch_nil_iff.mpr rfl⟩⟩⟩⟩
  have e0 : env 0 = Spec.u64Val line := rfl
  have e1 : env 1 = Spec.u64Val lineEnd := rfl
  have e2 : env 2 = .bool hasEnd := rfl
  have e3 : env 3 = Spec.u64Val lineCount := rfl
  have v0 := eval_var64 e0
  have v1 := eval_var64 e1
  have v3 := eval_var64 e3
  have hP : (SymBool.cmp .gt (.var 0 .i64 false) (.var 3 .i64 false)).eval env =
      decide (lineCount.toNat < line.toNat) :=
    (cmp_u64 v0 v3 line.isLt lineCount.isLt).2.2.1
  have hQ : (SymBool.cmp .gt (.var 1 .i64 false) (.var 3 .i64 false)).eval env =
      decide (lineCount.toNat < lineEnd.toNat) :=
    (cmp_u64 v1 v3 lineEnd.isLt lineCount.isLt).2.2.1
  have hH : (SymBool.var 2).eval env = hasEnd := eval_var_bool e2
  refine returnsVal_of_leaves 64 rfl rfl env hArgs hValid (ps := b0Leaves) rfl ?_
  refine leavesOk_cons rfl ?_ (leavesOk_cons rfl ?_ (leavesOk_cons rfl ?_
    (leavesOk_cons rfl ?_ True.intro)))
  · intro hpc
    simp only [eval_and, eval_not, hP, hH] at hpc
    exact b0_core1 _ (decide (lineCount.toNat < lineEnd.toNat)) _ hpc
  · intro hpc
    simp only [eval_and, eval_not, hP, hQ, hH] at hpc
    exact b0_core2 _ _ _ hpc
  · intro hpc
    simp only [eval_and, eval_not, hP, hQ, hH] at hpc
    exact b0_core3 _ _ _ hpc
  · intro hpc
    simp only [hP] at hpc
    exact b0_core4 _ (decide (lineCount.toNat < lineEnd.toNat)) hasEnd hpc

private noncomputable def b1Leaves : List SymProgLeaf :=
  [ ⟨.not (.bin .eq (.var 0) (.var 2)), .bool (.lit false), []⟩,
    ⟨.bin .eq (.var 0) (.var 2), .bool (.cmp .ge (.var 3 .i64 false) (.var 1 .i64 false)), []⟩ ]

private theorem body1_verified :
    BodyVerified Captured.program 1 Captured.body_1
      (Spec.specs.safety Captured.body_1.identity) := by
  refine ⟨rfl, rfl, fun args hValid _ => ?_⟩
  have hM : checkArgsMatch args [.bool, .int .i64 false, .bool, .int .i64 false] = true := hValid
  let ⟨v0, r1, h1, hv0, hr1⟩ := checkArgsMatch_cons_iff.mp hM
  let ⟨v1, r2, h2, hv1, hr2⟩ := checkArgsMatch_cons_iff.mp hr1
  let ⟨v2, r3, h3, hv2, hr3⟩ := checkArgsMatch_cons_iff.mp hr2
  let ⟨v3, r4, h4, hv3, hr4⟩ := checkArgsMatch_cons_iff.mp hr3
  have h5 : r4 = [] := checkArgsMatch_nil_iff.mp hr4
  let ⟨b0, hb0⟩ := checkVal_bool_iff.mp hv0
  let ⟨b2, hb2⟩ := checkVal_bool_iff.mp hv2
  let ⟨bits1, hs1, ht1⟩ := checkVal_int_iff.mp hv1
  let ⟨bits3, hs3, ht3⟩ := checkVal_int_iff.mp hv3
  have hArgsEq : args = [Val.bool b0, Val.scalar ⟨.i64, false, bits1⟩, Val.bool b2,
      Val.scalar ⟨.i64, false, bits3⟩] := by
    rw [h1, h2, h3, h4, h5, hb0, hb2, hs1, hs3]
  subst hArgsEq
  let env : SymEnv := fun i =>
    match i with
    | 0 => .bool b0
    | 1 => .scalar ⟨.i64, false, bits1⟩
    | 2 => .bool b2
    | _ => .scalar ⟨.i64, false, bits3⟩
  have hMap : [SymVal.bool (.var 0), .scalar (.var 1 .i64 false),
      .bool (.var 2), .scalar (.var 3 .i64 false)].map (SymVal.eval env) =
      [Val.bool b0, Val.scalar ⟨.i64, false, bits1⟩, Val.bool b2,
        Val.scalar ⟨.i64, false, bits3⟩] := by
    show [Val.bool b0, .scalar ⟨.i64, false, truncateBitsComp .i64 bits1⟩, .bool b2,
        .scalar ⟨.i64, false, truncateBitsComp .i64 bits3⟩] = _
    rw [truncateBitsComp_eq, truncateBitsComp_eq, ht1, ht3]
  have hArgs : ValidEntryArgs Captured.body_1 ([SymVal.bool (.var 0),
      .scalar (.var 1 .i64 false), .bool (.var 2), .scalar (.var 3 .i64 false)].map
        (SymVal.eval env)) := by
    rw [hMap]
    exact hValid
  have hConds : ∀ lf, lf ∈ b1Leaves → lf.pathCond.eval env = true →
      condsHold env lf.conds = true := by
    intro lf hm _
    cases hm with
    | head _ => rfl
    | tail _ hm =>
      cases hm with
      | head _ => rfl
      | tail _ hm => cases hm
  have hRes := symProgRunPaths_entry_behavior (p := Captured.program) (defId := 1) rfl rfl env
    hArgs (fuel := 64) (pruneLeaves := false) (leaves := b1Leaves) rfl hConds
  rw [hMap] at hRes
  exact hRes.1

private theorem b1_core1 (o c d : Bool) :
    (!(o == c)) = true → Val.bool false = Val.bool ((o == c) && d) := by
  cases o <;> cases c <;> cases d <;> first | (intro _; rfl) | (intro hpc; cases hpc)

private theorem b1_core2 (o c d : Bool) :
    (o == c) = true → Val.bool d = Val.bool ((o == c) && d) := by
  cases o <;> cases c <;> cases d <;> first | (intro _; rfl) | (intro hpc; cases hpc)

private theorem prop_b1 (openLen closeLen : BitVec 64) (openTick closeTick : Bool) :
    Spec.returnsVal Captured.program 1
      [.bool openTick, Spec.u64Val openLen, .bool closeTick, Spec.u64Val closeLen]
      (.bool ((openTick == closeTick) && decide (openLen.toNat ≤ closeLen.toNat))) := by
  let env : SymEnv := fun i =>
    match i with
    | 0 => .bool openTick
    | 1 => Spec.u64Val openLen
    | 2 => .bool closeTick
    | _ => Spec.u64Val closeLen
  have hArgs : [SymVal.bool (.var 0), .scalar (.var 1 .i64 false),
      .bool (.var 2), .scalar (.var 3 .i64 false)].map (SymVal.eval env) =
      [.bool openTick, Spec.u64Val openLen, .bool closeTick, Spec.u64Val closeLen] := by
    show [.bool openTick,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 openLen.toNat)⟩,
          .bool closeTick,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 closeLen.toNat)⟩] =
      [.bool openTick, Spec.u64Val openLen, .bool closeTick, Spec.u64Val closeLen]
    rw [trunc_u64 openLen, trunc_u64 closeLen]
    rfl
  have hValid : ValidEntryArgs Captured.body_1
      [.bool openTick, Spec.u64Val openLen, .bool closeTick, Spec.u64Val closeLen] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨openTick, rfl⟩,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 openLen,
        checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨closeTick, rfl⟩,
          checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 closeLen,
            checkArgsMatch_nil_iff.mpr rfl⟩⟩⟩⟩
  have e0 : env 0 = .bool openTick := rfl
  have e1 : env 1 = Spec.u64Val openLen := rfl
  have e2 : env 2 = .bool closeTick := rfl
  have e3 : env 3 = Spec.u64Val closeLen := rfl
  have v1 := eval_var64 e1
  have v3 := eval_var64 e3
  have hGe : (SymBool.cmp .ge (.var 3 .i64 false) (.var 1 .i64 false)).eval env =
      decide (openLen.toNat ≤ closeLen.toNat) :=
    (cmp_u64 v3 v1 closeLen.isLt openLen.isLt).2.2.2
  have hEq : (SymBool.bin .eq (.var 0) (.var 2)).eval env = (openTick == closeTick) := by
    rw [eval_beq, eval_var_bool e0, eval_var_bool e2]
  refine returnsVal_of_leaves 64 rfl rfl env hArgs hValid (ps := b1Leaves) rfl ?_
  refine leavesOk_cons rfl ?_ (leavesOk_cons rfl ?_ True.intro)
  · intro hpc
    simp only [eval_not, hEq] at hpc
    exact b1_core1 openTick closeTick _ hpc
  · intro hpc
    rw [hEq] at hpc
    dsimp only [SymVal.eval]
    rw [hGe]
    exact b1_core2 openTick closeTick _ hpc

private noncomputable def b2Leaves : List SymProgLeaf :=
  [ ⟨.bin .bitAnd (.not (.var 1))
        (.not (.cmp .ge (.var 0 .i64 false) (.lit ⟨.i64, false, BitVec.ofNat 128 32⟩))),
      .scalar (.lit ⟨.i8, false, BitVec.ofNat 128 0⟩), []⟩,
    ⟨.bin .bitAnd (.not (.var 1))
        (.cmp .ge (.var 0 .i64 false) (.lit ⟨.i64, false, BitVec.ofNat 128 32⟩)),
      .scalar (.lit ⟨.i8, false, BitVec.ofNat 128 2⟩), []⟩,
    ⟨.var 1, .scalar (.lit ⟨.i8, false, BitVec.ofNat 128 1⟩), []⟩ ]

private theorem b2_core1 (c g : Bool) :
    (!c && !g) = true → Spec.u8Lit 0 = Spec.u8Lit (cond c 1 (cond g 2 0)) := by
  cases c <;> cases g <;> first | (intro _; rfl) | (intro hpc; cases hpc)

private theorem b2_core2 (c g : Bool) :
    (!c && g) = true → Spec.u8Lit 2 = Spec.u8Lit (cond c 1 (cond g 2 0)) := by
  cases c <;> cases g <;> first | (intro _; rfl) | (intro hpc; cases hpc)

private theorem b2_core3 (c g : Bool) :
    c = true → Spec.u8Lit 1 = Spec.u8Lit (cond c 1 (cond g 2 0)) := by
  cases c <;> cases g <;> first | (intro _; rfl) | (intro hpc; cases hpc)

private theorem prop_b2 (checked : BitVec 64) (cached : Bool) :
    Spec.returnsVal Captured.program 2 [Spec.u64Val checked, .bool cached]
      (Spec.u8Lit (Spec.fileAdmitExpected checked cached)) := by
  let env : SymEnv := fun i =>
    match i with
    | 0 => Spec.u64Val checked
    | _ => .bool cached
  have hArgs : [SymVal.scalar (.var 0 .i64 false), .bool (.var 1)].map (SymVal.eval env) =
      [Spec.u64Val checked, .bool cached] := by
    show [.scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 checked.toNat)⟩,
          .bool cached] = [Spec.u64Val checked, .bool cached]
    rw [trunc_u64 checked]
    rfl
  have hValid : ValidEntryArgs Captured.body_2 [Spec.u64Val checked, .bool cached] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 checked,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_bool_iff.mpr ⟨cached, rfl⟩,
        checkArgsMatch_nil_iff.mpr rfl⟩⟩
  have e0 : env 0 = Spec.u64Val checked := rfl
  have e1 : env 1 = .bool cached := rfl
  have hLit : (SymScalar.lit ⟨.i64, false, BitVec.ofNat 128 32⟩).eval env =
      ⟨.i64, false, BitVec.ofNat 128 32⟩ := rfl
  have v0 := eval_var64 e0
  have hG : (SymBool.cmp .ge (.var 0 .i64 false)
      (.lit ⟨.i64, false, BitVec.ofNat 128 32⟩)).eval env = decide (32 ≤ checked.toNat) :=
    (cmp_u64 v0 hLit checked.isLt (by decide)).2.2.2
  have hC : (SymBool.var 1).eval env = cached := eval_var_bool e1
  refine returnsVal_of_leaves 64 rfl rfl env hArgs hValid (ps := b2Leaves) rfl ?_
  refine leavesOk_cons rfl ?_ (leavesOk_cons rfl ?_ (leavesOk_cons rfl ?_ True.intro))
  · intro hpc
    simp only [eval_and, eval_not, hG, hC] at hpc
    exact b2_core1 _ _ hpc
  · intro hpc
    simp only [eval_and, eval_not, hG, hC] at hpc
    exact b2_core2 _ _ hpc
  · intro hpc
    rw [hC] at hpc
    exact b2_core3 _ (decide (32 ≤ checked.toNat)) hpc

private noncomputable def b3Leaves : List SymProgLeaf :=
  [ ⟨.not (.cmp .lt (.var 0 .i64 false) (.lit ⟨.i64, false, BitVec.ofNat 128 8⟩)),
      .bool (.lit false), []⟩,
    ⟨.bin .bitAnd (.cmp .lt (.var 0 .i64 false) (.lit ⟨.i64, false, BitVec.ofNat 128 8⟩))
        (.not (.cmp .le (.var 2 .i64 false) (.lit ⟨.i64, false, BitVec.ofNat 128 262144⟩))),
      .bool (.lit false), []⟩,
    ⟨.bin .bitAnd (.cmp .lt (.var 0 .i64 false) (.lit ⟨.i64, false, BitVec.ofNat 128 8⟩))
        (.cmp .le (.var 2 .i64 false) (.lit ⟨.i64, false, BitVec.ofNat 128 262144⟩)),
      .bool (.cmp .le (.var 1 .i64 false)
        (.binOp .sub (.lit ⟨.i64, false, BitVec.ofNat 128 262144⟩) (.var 2 .i64 false))), []⟩ ]

private theorem prop_b3 (blocksKept bytesKept blockBytes : BitVec 64) :
    Spec.returnsVal Captured.program 3
      [Spec.u64Val blocksKept, Spec.u64Val bytesKept, Spec.u64Val blockBytes]
      (.bool (decide (blocksKept.toNat < 8 ∧ bytesKept.toNat + blockBytes.toNat ≤ 262144))) := by
  let env : SymEnv := fun i =>
    match i with
    | 0 => Spec.u64Val blocksKept
    | 1 => Spec.u64Val bytesKept
    | _ => Spec.u64Val blockBytes
  have hArgs : [SymVal.scalar (.var 0 .i64 false), .scalar (.var 1 .i64 false),
      .scalar (.var 2 .i64 false)].map (SymVal.eval env) =
      [Spec.u64Val blocksKept, Spec.u64Val bytesKept, Spec.u64Val blockBytes] := by
    show [.scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 blocksKept.toNat)⟩,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 bytesKept.toNat)⟩,
          .scalar ⟨.i64, false, truncateBitsComp .i64 (BitVec.ofNat 128 blockBytes.toNat)⟩] =
      [Spec.u64Val blocksKept, Spec.u64Val bytesKept, Spec.u64Val blockBytes]
    rw [trunc_u64 blocksKept, trunc_u64 bytesKept, trunc_u64 blockBytes]
    rfl
  have hValid : ValidEntryArgs Captured.body_3
      [Spec.u64Val blocksKept, Spec.u64Val bytesKept, Spec.u64Val blockBytes] :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 blocksKept,
      checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 bytesKept,
        checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, checkVal_u64 blockBytes,
          checkArgsMatch_nil_iff.mpr rfl⟩⟩⟩
  have e0 : env 0 = Spec.u64Val blocksKept := rfl
  have e1 : env 1 = Spec.u64Val bytesKept := rfl
  have e2 : env 2 = Spec.u64Val blockBytes := rfl
  have hL8 : (SymScalar.lit ⟨.i64, false, BitVec.ofNat 128 8⟩).eval env =
      ⟨.i64, false, BitVec.ofNat 128 8⟩ := rfl
  have hLCap : (SymScalar.lit ⟨.i64, false, BitVec.ofNat 128 262144⟩).eval env =
      ⟨.i64, false, BitVec.ofNat 128 262144⟩ := rfl
  have v0 := eval_var64 e0
  have v1 := eval_var64 e1
  have v2 := eval_var64 e2
  have hA : (SymBool.cmp .lt (.var 0 .i64 false)
      (.lit ⟨.i64, false, BitVec.ofNat 128 8⟩)).eval env = decide (blocksKept.toNat < 8) :=
    (cmp_u64 v0 hL8 blocksKept.isLt (by decide)).1
  have hB : (SymBool.cmp .le (.var 2 .i64 false)
      (.lit ⟨.i64, false, BitVec.ofNat 128 262144⟩)).eval env =
      decide (blockBytes.toNat ≤ 262144) :=
    (cmp_u64 v2 hLCap blockBytes.isLt (by decide)).2.1
  refine returnsVal_of_leaves 64 rfl rfl env hArgs hValid (ps := b3Leaves) rfl ?_
  refine leavesOk_cons rfl ?_ (leavesOk_cons rfl ?_ (leavesOk_cons rfl ?_ True.intro))
  · intro hpc
    simp only [eval_not, hA] at hpc
    have hn : ¬ (blocksKept.toNat < 8) :=
      of_decide_eq_false (bool_not_true_eq_false hpc)
    exact congrArg Val.bool (decide_eq_false (fun h => hn h.1)).symm
  · intro hpc
    simp only [eval_and, eval_not, hA, hB] at hpc
    have hn : ¬ (blockBytes.toNat ≤ 262144) :=
      of_decide_eq_false (bool_not_true_eq_false (bool_and_right hpc))
    exact congrArg Val.bool
      (decide_eq_false (fun h => hn (Nat.le_trans (Nat.le_add_left _ _) h.2))).symm
  · intro hpc
    simp only [eval_and, hA, hB] at hpc
    have hk : blocksKept.toNat < 8 := of_decide_eq_true (bool_and_left hpc)
    have hb : blockBytes.toNat ≤ 262144 := of_decide_eq_true (bool_and_right hpc)
    have hSub : (SymScalar.binOp .sub (.lit ⟨.i64, false, BitVec.ofNat 128 262144⟩)
        (.var 2 .i64 false)).eval env =
        ⟨.i64, false, BitVec.ofNat 128 (262144 - blockBytes.toNat)⟩ :=
      eval_sub_u64 hLCap v2 (by decide) blockBytes.isLt hb
    have hLe : (SymBool.cmp .le (.var 1 .i64 false) (.binOp .sub
        (.lit ⟨.i64, false, BitVec.ofNat 128 262144⟩) (.var 2 .i64 false))).eval env =
        decide (bytesKept.toNat ≤ 262144 - blockBytes.toNat) :=
      (cmp_u64 v1 hSub bytesKept.isLt
        (Nat.lt_of_le_of_lt (Nat.sub_le _ _) (by decide))).2.1
    dsimp only [SymVal.eval]
    rw [hLe]
    refine congrArg Val.bool (decide_congr ⟨fun h => ⟨hk, ?_⟩, fun h => ?_⟩)
    · omega
    · omega

public theorem verify : Expected.claim := by
  refine ⟨rfl, rfl, rfl, rfl, rfl, rfl, ?_, ?_⟩
  · have hAll : BodiesVerified Captured.program Spec.specs 0 Captured.program.bodies :=
      ⟨body0_verified, body1_verified, body2_verified, body3_verified, True.intro⟩
    intro defId body found
    have hSub := bodiesVerified_getElem hAll defId body found
    rw [Nat.zero_add] at hSub
    exact hSub
  · exact ⟨rfl, prop_b0, prop_b1, prop_b2, prop_b3⟩

end Proof
