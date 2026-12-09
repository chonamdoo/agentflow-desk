module
prelude
public import Trusted.MirSemantics

@[expose] public section

namespace Spec

open Trusted.MirAst Trusted.MirSemantics

noncomputable def u64Val (x : BitVec 64) : Val :=
  .scalar ⟨.i64, false, BitVec.ofNat 128 x.toNat⟩

noncomputable def u8Lit (n : Nat) : Val :=
  .scalar ⟨.i8, false, BitVec.ofNat 128 n⟩

noncomputable def returnsVal (p : Program) (idx : DefId) (args : List Val) (ret : Val) : Prop :=
  Behavior (entryProgForBody p idx) { args := args } (.returned ⟨ret, ⟨[]⟩⟩)

noncomputable def lineRangeExpected (line lineEnd lineCount : BitVec 64) (hasEnd : Bool) : Nat :=
  cond (decide (lineCount.toNat < line.toNat) || (hasEnd && decide (lineCount.toNat < lineEnd.toNat))) 1 0

noncomputable def fileAdmitExpected (checked : BitVec 64) (cached : Bool) : Nat :=
  cond cached 1 (cond (decide (32 ≤ checked.toNat)) 2 0)

noncomputable def groundingContract (p : Program) : Prop :=
  p.bodies.length = 4 ∧
  (∀ line lineEnd lineCount : BitVec 64, ∀ hasEnd : Bool,
    returnsVal p 0 [u64Val line, u64Val lineEnd, .bool hasEnd, u64Val lineCount]
      (u8Lit (lineRangeExpected line lineEnd lineCount hasEnd))) ∧
  (∀ openLen closeLen : BitVec 64, ∀ openTick closeTick : Bool,
    returnsVal p 1 [.bool openTick, u64Val openLen, .bool closeTick, u64Val closeLen]
      (.bool ((openTick == closeTick) && decide (openLen.toNat ≤ closeLen.toNat)))) ∧
  (∀ checked : BitVec 64, ∀ cached : Bool,
    returnsVal p 2 [u64Val checked, .bool cached] (u8Lit (fileAdmitExpected checked cached))) ∧
  (∀ blocksKept bytesKept blockBytes : BitVec 64,
    returnsVal p 3 [u64Val blocksKept, u64Val bytesKept, u64Val blockBytes]
      (.bool (decide (blocksKept.toNat < 8 ∧ bytesKept.toNat + blockBytes.toNat ≤ 262144))))

noncomputable def specs : Specs :=
  { safety := fun _ _ => True
    property := groundingContract }

end Spec

end
