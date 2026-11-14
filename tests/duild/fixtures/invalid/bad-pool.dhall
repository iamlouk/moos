-- duild declares no pools, so anything but ninja's built-in `console` is an
-- "unknown pool name" at build time.
let b = ./base.dhall

in  b.variant
      "bad-pool"
      [ b.phony "all"
      , b.recipe "app" [ "app" ] ⫽ { pool = Some "link" }
      ]
      [ "all" ]
