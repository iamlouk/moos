-- A phony edge renders only `build <name>: phony <deps>`: its env would be
-- dropped without a word.
let b = ./base.dhall

in  b.variant
      "phony-env"
      [ b.phony "all"
          ⫽ { env = Map/fromList Text Text [ { mapKey = "WHO", mapValue = "duild" } ] }
      ]
      [ "all" ]
