module
prelude
public import Trusted.MirSemantics

@[expose] public section

namespace Spec

open Trusted.MirAst Trusted.MirSemantics

noncomputable def u64Val (x : BitVec 64) : Val :=
  .scalar ⟨.i64, false, BitVec.ofNat 128 x.toNat⟩

noncomputable def u64Lit (n : Nat) : Val :=
  .scalar ⟨.i64, false, BitVec.ofNat 128 n⟩

noncomputable def u8Val (x : BitVec 8) : Val :=
  .scalar ⟨.i8, false, BitVec.ofNat 128 x.toNat⟩

noncomputable def u8Lit (n : Nat) : Val :=
  .scalar ⟨.i8, false, BitVec.ofNat 128 n⟩

noncomputable def returnsVal (p : Program) (idx : DefId) (args : List Val) (ret : Val) : Prop :=
  Behavior (entryProgForBody p idx) { args := args } (.returned ⟨ret, ⟨[]⟩⟩)

noncomputable def holdGateContract (p : Program) : Prop :=
  p.bodies.length = 4 ∧
  (∀ last : BitVec 64, returnsVal p 0 [u64Val last, u64Lit 0] (.bool false)) ∧
  (∀ g : BitVec 64, returnsVal p 0 [u64Val g, u64Val g] (.bool false)) ∧
  (∀ last gen : BitVec 64, gen.toNat < last.toNat → returnsVal p 0 [u64Val last, u64Val gen] (.bool false)) ∧
  (∀ last gen : BitVec 64, last.toNat < gen.toNat → returnsVal p 0 [u64Val last, u64Val gen] (.bool true)) ∧
  (∀ seen estop : BitVec 64, returnsVal p 1 [.bool false, u64Val seen, u64Val estop] (.bool true)) ∧
  (∀ e : BitVec 64, returnsVal p 1 [.bool true, u64Val e, u64Val e] (.bool false)) ∧
  (∀ seen estop : BitVec 64, estop.toNat < seen.toNat → returnsVal p 1 [.bool true, u64Val seen, u64Val estop] (.bool false)) ∧
  (∀ seen estop : BitVec 64, seen.toNat < estop.toNat → returnsVal p 1 [.bool true, u64Val seen, u64Val estop] (.bool true)) ∧
  (∀ seen estop : BitVec 64, ∀ sa hold act : Bool,
    returnsVal p 2 [.bool false, u64Val seen, .bool sa, .bool hold, .bool act, u64Val estop] (.bool true)) ∧
  (∀ e : BitVec 64, ∀ sa hold act : Bool,
    returnsVal p 2 [.bool true, u64Val e, .bool sa, .bool hold, .bool act, u64Val e] (.bool (act && sa && !hold))) ∧
  (∀ seen estop : BitVec 64, ∀ sa hold act : Bool,
    estop.toNat < seen.toNat →
    returnsVal p 2 [.bool true, u64Val seen, .bool sa, .bool hold, .bool act, u64Val estop] (.bool false)) ∧
  (∀ seen estop : BitVec 64, ∀ sa hold act : Bool,
    seen.toNat < estop.toNat →
    returnsVal p 2 [.bool true, u64Val seen, .bool sa, .bool hold, .bool act, u64Val estop] (.bool true)) ∧
  (∀ hold obs : BitVec 64, returnsVal p 3 [u8Lit 0, u64Val hold, u64Val obs] (u8Lit 1)) ∧
  (∀ hold obs : BitVec 64, returnsVal p 3 [u8Lit 1, u64Val hold, u64Val obs] (u8Lit 2)) ∧
  (∀ e : BitVec 64, returnsVal p 3 [u8Lit 2, u64Val e, u64Val e] (u8Lit 3)) ∧
  (∀ hold obs : BitVec 64, obs.toNat < hold.toNat → returnsVal p 3 [u8Lit 2, u64Val hold, u64Val obs] (u8Lit 3)) ∧
  (∀ hold obs : BitVec 64, hold.toNat < obs.toNat → returnsVal p 3 [u8Lit 2, u64Val hold, u64Val obs] (u8Lit 0)) ∧
  (∀ tag : BitVec 8, ∀ hold obs : BitVec 64, 3 ≤ tag.toNat → returnsVal p 3 [u8Val tag, u64Val hold, u64Val obs] (u8Lit 1))

noncomputable def specs : Specs :=
  { safety := fun _ _ => True
    property := holdGateContract }

end Spec

end
