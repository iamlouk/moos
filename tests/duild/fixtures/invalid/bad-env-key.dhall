-- `env` names are rendered unquoted (`env K=V ...`), so a name with a space
-- would silently set the wrong variable.
let b = ./base.dhall

in  b.variant
      "bad-env-key"
      [ b.phony "all"
      , b.recipe "app" [ "app" ]
          ⫽ { env = Map/fromList Text Text [ { mapKey = "BAD KEY", mapValue = "1" } ] }
      ]
      [ "all" ]
