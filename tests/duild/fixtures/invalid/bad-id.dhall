-- `id` names build/<id>/, so `..` would write outside build/.
let b = ./base.dhall

in  b.variant "../escape" [ b.phony "all" ] [ "all" ]
