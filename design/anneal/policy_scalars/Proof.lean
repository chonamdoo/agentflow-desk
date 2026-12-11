module
prelude
public import Expected
import ScalarProof
import Init.Omega

namespace Proof
open Trusted.MirAst Trusted.MirSemantics Anneal.MirWp Anneal.MirTotal Anneal.AiPcc
open Anneal.MirSymExec Anneal.MirSymExec.SymTree Anneal.MirSymExecCall ScalarSpec ScalarProof

private theorem returnsOfRun {body : Body} {args : List Val} {v : Val}
    (h : Runs body 32 args v) : Returns body args v := (run_initial_success h).2

private theorem access (normal estop disabled : Bool) :
    returnsVal Captured.program 0 [.bool normal, .bool estop, .bool disabled]
      (unsigned .i8 (if normal && !estop && !disabled then 1 else 0)) := by
  apply behavior_of_returns (body := Captured.body_0) rfl rfl
  · repeat (refine checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, ?_, ?_⟩ <;>
      first | exact checkVal_bool_iff.mpr ⟨_, rfl⟩ | exact validUnsigned _ _ | skip)
    exact checkArgsMatch_nil_iff.mpr rfl
  · cases normal <;> cases estop <;> cases disabled <;>
      apply returnsOfRun <;> rfl

private theorem advance (rejected : Bool) :
    returnsVal Captured.program 1 [.bool rejected] (unsigned .i8 (if rejected then 0 else 1)) := by
  apply behavior_of_returns (body := Captured.body_1) rfl rfl
  · repeat (refine checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, ?_, ?_⟩ <;>
      first | exact checkVal_bool_iff.mpr ⟨_, rfl⟩ | exact validUnsigned _ _ | skip)
    exact checkArgsMatch_nil_iff.mpr rfl
  · cases rejected <;> apply returnsOfRun <;> rfl

private theorem inherited : narrows Captured.program 4 := by
  apply narrowing (body := Captured.body_4) rfl rfl _ rfl
  intro parent requested owner
  repeat (refine checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, ?_, ?_⟩ <;>
      first | exact checkVal_bool_iff.mpr ⟨_, rfl⟩ | exact validUnsigned _ _ | skip)
  exact checkArgsMatch_nil_iff.mpr rfl

private theorem contract : Spec.contract Captured.program := by
  refine ⟨access, advance, inherited, ?_⟩
  intro parent requested tighterParent tighterRequest required owner tighterOwner hp hr ho denied
  refine ⟨(inherited parent requested owner).1, (inherited tighterParent tighterRequest tighterOwner).1, ?_⟩
  cases owner <;> cases tighterOwner <;> simp [rank] at ho denied ⊢ <;> omega

public theorem verify : Expected.claim := by
  refine ⟨rfl, rfl, rfl, rfl, rfl, rfl, ?_, contract⟩
  have allBodies : BodiesVerified Captured.program Spec.specs 0 Captured.program.bodies := by
    refine ⟨?_, ?_, ?_, ?_, ?_, True.intro⟩
    · exact verifiedThree .flag .flag .flag rfl rfl rfl rfl ⟨_, rfl⟩
    · exact AutoProve.bodyVerified_of_autoVerifyAcyclic rfl rfl rfl
    · exact AutoProve.bodyVerified_of_autoVerifyAcyclic rfl rfl rfl
    · exact verifiedThree .byte .flag .flag rfl rfl rfl rfl ⟨_, rfl⟩
    · exact verifiedThree .byte .byte .flag rfl rfl rfl rfl ⟨_, rfl⟩
  intro i body found
  have verified := bodiesVerified_getElem allBodies i body found
  rw [Nat.zero_add] at verified
  exact verified

end Proof
