module
prelude
public import ScalarSpec

@[expose] public section
namespace Spec
open Trusted.MirAst Trusted.MirSemantics ScalarSpec

noncomputable def contract (p : Program) : Prop :=
  (∀ observed batch : BitVec 64,
    returnsVal p 0 [unsigned .i64 observed.toNat, unsigned .i64 batch.toNat]
      (unsigned .i8 (if observed.toNat = batch.toNat then 1 else 0))) ∧
  (∀ (state : BitVec 8) (estop epochMatch : Bool),
    returnsVal p 1 [unsigned .i8 state.toNat, .bool estop, .bool epochMatch]
      (.bool (decide (state.toNat = 1) && !estop && epochMatch))) ∧
  narrows p 2

noncomputable def specs : Specs := { safety := fun _ _ => True, property := contract }
end Spec
end
