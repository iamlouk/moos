-- A target name that is another target's output renders two edges for the same
-- path: the alias phony edge and the recipe edge.
let b = ./base.dhall

in  b.variant
      "name-collides"
      [ b.phony "all", b.phony "foo.o", b.recipe "obj" [ "foo.o" ] ]
      [ "all" ]
