module
prelude
public import ScalarSpec

@[expose] public section
namespace Spec
open Trusted.MirAst Trusted.MirSemantics ScalarSpec

def legalEdge (src dst : Nat) : Prop :=
  (src = 0 ∧ (dst = 1 ∨ dst = 5)) ∨ (src = 1 ∧ (dst = 2 ∨ dst = 5)) ∨
  ((src = 2 ∨ src = 6) ∧ dst = 5) ∨ (src = 3 ∧ dst = 6)
instance (src dst : Nat) : Decidable (legalEdge src dst) := by unfold legalEdge; infer_instance

noncomputable def grantReturns (p : Program) (a b : BitVec 8) (result : Nat) : Prop :=
  returnsVal p 4 [unsigned .i8 a.toNat, unsigned .i8 b.toNat] (unsigned .i8 result)

noncomputable def contract (p : Program) : Prop :=
  (∀ observed batch : BitVec 64,
    returnsVal p 0 [unsigned .i64 observed.toNat, unsigned .i64 batch.toNat]
      (unsigned .i8 (if observed.toNat = batch.toNat then 1 else 0))) ∧
  (∀ (state : BitVec 8) (estop epochMatch : Bool),
    returnsVal p 1 [unsigned .i8 state.toNat, .bool estop, .bool epochMatch]
      (.bool (decide (state.toNat = 1) && !estop && epochMatch))) ∧
  narrows p 2 ∧
  (∀ src dst : BitVec 8, returnsVal p 3 [unsigned .i8 src.toNat, unsigned .i8 dst.toNat]
    (.bool (decide (legalEdge src.toNat dst.toNat)))) ∧
  (∀ a b : BitVec 8, let limit := min a.toNat b.toNat
    grantReturns p a b limit ∧ grantReturns p b a limit ∧ grantReturns p a a a.toNat ∧
    ∀ x y : BitVec 8, x.toNat ≤ a.toNat → y.toNat ≤ b.toNat →
      grantReturns p x y (min x.toNat y.toNat) ∧ min x.toNat y.toNat ≤ limit)

noncomputable def specs : Specs := { safety := fun _ _ => True, property := contract }
end Spec
end
