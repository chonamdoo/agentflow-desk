module
prelude
public import Trusted.MirSemantics

@[expose] public section
namespace ScalarSpec
open Trusted.MirAst Trusted.MirSemantics

noncomputable def unsigned (w : IntWidth) (n : Nat) : Val :=
  .scalar ⟨w, false, BitVec.ofNat 128 n⟩

noncomputable def returnsVal (p : Program) (i : DefId) (args : List Val) (v : Val) : Prop :=
  Behavior (entryProgForBody p i) { args := args } (.returned ⟨v, ⟨[]⟩⟩)

def rank (parent requested : BitVec 8) (owner : Bool) : Nat :=
  let inherited := min parent.toNat requested.toNat
  if owner then inherited else min inherited 1

noncomputable def returnsRank (p : Program) (i : DefId) (parent requested : BitVec 8)
    (owner : Bool) : Prop :=
  returnsVal p i [unsigned .i8 parent.toNat, unsigned .i8 requested.toNat, .bool owner]
    (unsigned .i8 (rank parent requested owner))

noncomputable def narrows (p : Program) (i : DefId) : Prop :=
  ∀ (parent requested : BitVec 8) (owner : Bool),
    let level := rank parent requested owner
    returnsRank p i parent requested owner ∧ level ≤ parent.toNat ∧ (owner = false → level ≤ 1)

end ScalarSpec
end
