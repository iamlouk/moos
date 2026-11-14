-- `default` naming a target that is not in the graph: ninja would fail with
-- "unknown target" instead of duild saying which name is wrong.
let b = ./base.dhall

in  b.variant "missing-default" [ b.phony "all" ] [ "nope" ]
