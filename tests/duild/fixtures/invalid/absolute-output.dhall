-- An absolute output makes ninja discard every depfile of that edge (its target
-- spelling no longer matches), so the edge stays permanently dirty.
let b = ./base.dhall

in  b.variant
      "absolute-output"
      [ b.phony "all"
      , b.recipe "app" [ "/tmp/duild-absolute-app" ]
      ]
      [ "all" ]
