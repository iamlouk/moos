-- A target with outputs but an empty cmd has no rule to run. It used to reach
-- the renderer's rule map and panic on a HashMap index.
let b = ./base.dhall

in  b.variant
      "outputs-no-cmd"
      [ b.phony "all", b.duild.targetDefaults ⫽ { name = "obj/foo.o", outputs = [ "foo.o" ] } ]
      [ "all" ]
