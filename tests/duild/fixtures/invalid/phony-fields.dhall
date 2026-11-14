-- A phony edge has no recipe, so restat (and inputs/implicitInputs/depfile)
-- would be silently dropped by the renderer.
let b = ./base.dhall

in  b.variant
      "phony-fields"
      [ b.phony "all" ⫽ { restat = True } ]
      [ "all" ]
