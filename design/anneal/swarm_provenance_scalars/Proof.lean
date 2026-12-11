module
prelude
public import Expected
import ScalarProof
import Init.Omega

namespace Proof
open Trusted.MirAst Trusted.MirSemantics Anneal.MirWp Anneal.MirTotal Anneal.AiPcc
open Anneal.MirSymExec Anneal.MirSymExec.SymTree Anneal.MirSymExecCall ScalarSpec ScalarProof

private theorem epoch (observed batch : BitVec 64) :
    returnsVal Captured.program 0 [unsigned .i64 observed.toNat, unsigned .i64 batch.toNat]
      (unsigned .i8 (if observed.toNat = batch.toNat then 1 else 0)) := by
  let env : SymEnv := fun i => if i = 0 then unsigned .i64 observed.toNat else unsigned .i64 batch.toNat
  let a := SymScalar.var 0 .i64 false
  let b := SymScalar.var 1 .i64 false
  let eq := SymBool.cmp .eq a b
  let lit := fun (n : Nat) => SymVal.scalar (.lit ⟨.i8, false, BitVec.ofNat 128 n⟩)
  let paths : List SymProgLeaf := [⟨.not eq, lit 0, []⟩, ⟨eq, lit 1, []⟩]
  have va := varBits (env := env) (i := 0) .i64 observed rfl
  have vb := varBits (env := env) (i := 1) .i64 batch rfl
  have he : eq.eval env = decide (observed.toNat = batch.toNat) :=
    (comparisons va vb observed.isLt batch.isLt).1
  refine returnsOfPaths (body := Captured.body_0) rfl rfl env (sym := [.scalar a, .scalar b])
    ?_ ?_ (paths := paths) rfl ?_
  · change [Val.scalar (a.eval env), .scalar (b.eval env)] = _
    rw [va, vb]; rfl
  · repeat (refine checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, ?_, ?_⟩ <;>
      first | exact checkVal_bool_iff.mpr ⟨_, rfl⟩ | exact validUnsigned _ _ | skip)
    exact checkArgsMatch_nil_iff.mpr rfl
  · cases Nat.decEq observed.toNat batch.toNat with
    | isTrue h => simp [paths, pathsReturn, evalNot, he, h, lit, SymVal.eval, unsigned]; rfl
    | isFalse h => simp [paths, pathsReturn, evalNot, he, h, lit, SymVal.eval, unsigned]; rfl

private theorem dispatch (state : BitVec 8) (estop epochMatch : Bool) :
    returnsVal Captured.program 1 [unsigned .i8 state.toNat, .bool estop, .bool epochMatch]
      (.bool (decide (state.toNat = 1) && !estop && epochMatch)) := by
  let env : SymEnv := fun i => match i with
    | 0 => unsigned .i8 state.toNat | 1 => .bool estop | _ => .bool epochMatch
  let s := SymScalar.var 0 .i8 false
  let one := SymScalar.lit ⟨.i8, false, BitVec.ofNat 128 1⟩
  let eq := SymBool.cmp .eq s one
  let active := SymBool.var 1
  let paths : List SymProgLeaf := [
    ⟨.not eq, .bool (.lit false), []⟩,
    ⟨.bin .bitAnd eq (.not active), .bool (.var 2), []⟩,
    ⟨.bin .bitAnd eq active, .bool (.lit false), []⟩]
  have vs := varBits (env := env) (i := 0) .i8 state rfl
  have v1 : one.eval env = ⟨.i8, false, BitVec.ofNat 128 1⟩ := rfl
  have he : eq.eval env = decide (state.toNat = 1) := (comparisons vs v1 state.isLt (by decide)).1
  have ha : active.eval env = estop := rfl
  have hm : (SymBool.var 2).eval env = epochMatch := rfl
  refine returnsOfPaths (body := Captured.body_1) rfl rfl env
    (sym := [.scalar s, .bool active, .bool (.var 2)]) ?_ ?_ (paths := paths) rfl ?_
  · change [Val.scalar (s.eval env), .bool estop, .bool epochMatch] = _
    rw [vs]; rfl
  · repeat (refine checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, ?_, ?_⟩ <;>
      first | exact checkVal_bool_iff.mpr ⟨_, rfl⟩ | exact validUnsigned _ _ | skip)
    exact checkArgsMatch_nil_iff.mpr rfl
  · simp only [paths, pathsReturn, evalNot, evalAnd, he, ha, SymVal.eval, hm]
    cases Nat.decEq state.toNat 1 <;> cases estop <;> simp_all [SymBool.eval]

private theorem inherited : narrows Captured.program 2 := by
  apply narrowing (body := Captured.body_2) rfl rfl _ rfl
  intro parent requested owner
  repeat (refine checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, ?_, ?_⟩ <;>
      first | exact checkVal_bool_iff.mpr ⟨_, rfl⟩ | exact validUnsigned _ _ | skip)
  exact checkArgsMatch_nil_iff.mpr rfl

private theorem contract : Spec.contract Captured.program := by
  exact ⟨epoch, dispatch, inherited⟩

public theorem verify : Expected.claim := by
  refine ⟨rfl, rfl, rfl, rfl, rfl, rfl, ?_, contract⟩
  have allBodies : BodiesVerified Captured.program Spec.specs 0 Captured.program.bodies := by
    refine ⟨?_, ?_, ?_, True.intro⟩
    · exact AutoProve.bodyVerified_of_autoVerifyAcyclic rfl rfl rfl
    · exact verifiedThree .byte .flag .flag rfl rfl rfl rfl ⟨_, rfl⟩
    · exact verifiedThree .byte .byte .flag rfl rfl rfl rfl ⟨_, rfl⟩
  intro i body found
  have verified := bodiesVerified_getElem allBodies i body found
  rw [Nat.zero_add] at verified
  exact verified

end Proof
