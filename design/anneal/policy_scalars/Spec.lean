module
prelude
public import ScalarSpec

@[expose] public section
namespace Spec
open Trusted.MirAst Trusted.MirSemantics ScalarSpec

noncomputable def contract (p : Program) : Prop :=
  (∀ normal estop disabled : Bool,
    returnsVal p 0 [.bool normal, .bool estop, .bool disabled]
      (unsigned .i8 (if normal && !estop && !disabled then 1 else 0))) ∧
  (∀ rejected : Bool, returnsVal p 1 [.bool rejected] (unsigned .i8 (if rejected then 0 else 1))) ∧
  narrows p 4 ∧
  (∀ (parent requested tighterParent tighterRequest required : BitVec 8) (owner tighterOwner : Bool),
    tighterParent.toNat ≤ parent.toNat → tighterRequest.toNat ≤ requested.toNat →
    (tighterOwner = true → owner = true) → rank parent requested owner < required.toNat →
    returnsRank p 4 parent requested owner ∧
    returnsRank p 4 tighterParent tighterRequest tighterOwner ∧
      rank tighterParent tighterRequest tighterOwner < required.toNat)

noncomputable def specs : Specs := { safety := fun _ _ => True, property := contract }
end Spec
end
