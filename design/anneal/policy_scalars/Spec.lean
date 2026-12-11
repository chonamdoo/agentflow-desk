module
prelude
public import ScalarSpec

@[expose] public section
namespace Spec
open Trusted.MirAst Trusted.MirSemantics ScalarSpec

structure Caps where
  requested : BitVec 8
  shape : BitVec 8
  ownerCap : BitVec 8
  unattended : BitVec 8
  parent : BitVec 8
  attended : Bool
  blackbox : Bool
  owner : Bool

def ceiling (ownerCap unattended : Nat) (attended blackbox : Bool) : Nat :=
  let cap := if attended then ownerCap else min ownerCap unattended
  if blackbox then min cap 2 else cap

def effective (request shape cap parent : Nat) (owner : Bool) : Nat :=
  let level := min (min request shape) (min cap parent)
  if owner then level else min level 1

def Caps.limit (c : Caps) := ceiling c.ownerCap.toNat c.unattended.toNat c.attended c.blackbox
def Caps.level (c : Caps) := effective c.requested.toNat c.shape.toNat c.limit c.parent.toNat c.owner

def Caps.tighter (a b : Caps) : Prop :=
  a.requested.toNat ≤ b.requested.toNat ∧ a.shape.toNat ≤ b.shape.toNat ∧
  a.ownerCap.toNat ≤ b.ownerCap.toNat ∧ a.unattended.toNat ≤ b.unattended.toNat ∧
  a.parent.toNat ≤ b.parent.toNat ∧ (a.attended = true → b.attended = true) ∧
  (b.blackbox = true → a.blackbox = true) ∧ (a.owner = true → b.owner = true)

noncomputable def contract (p : Program) : Prop :=
  (∀ normal estop scopePaused projectPaused disabled : Bool,
    returnsVal p 0 [.bool normal, .bool estop, .bool scopePaused, .bool projectPaused, .bool disabled]
      (unsigned .i8 (if normal && !estop && !scopePaused && !projectPaused && !disabled then 1 else 0))) ∧
  (∀ rejected : Bool, returnsVal p 1 [.bool rejected] (unsigned .i8 (if rejected then 0 else 1))) ∧
  (∀ c : Caps,
    returnsVal p 2 [unsigned .i8 c.ownerCap.toNat, unsigned .i8 c.unattended.toNat,
      .bool c.attended, .bool c.blackbox] (unsigned .i8 c.limit) ∧
    returnsVal p 3 [unsigned .i8 c.requested.toNat, unsigned .i8 c.shape.toNat, unsigned .i8 c.limit,
      unsigned .i8 c.parent.toNat, .bool c.owner] (unsigned .i8 c.level) ∧
    (c.blackbox = true → c.level ≤ 2) ∧ (c.owner = false → c.level ≤ 1)) ∧
  (∀ a b : Caps, a.tighter b → a.level ≤ b.level)

noncomputable def specs : Specs := { safety := fun _ _ => True, property := contract }
end Spec
end
