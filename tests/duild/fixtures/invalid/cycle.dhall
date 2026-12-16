-- Two targets that depend on each other: ninja would recurse forever, so the
-- cycle is rejected at render time with the whole chain spelled out.
let b = ./base.dhall

let app = b.recipe "app" [ "app" ]

let obj = b.recipe "obj" [ "obj" ]

in  b.variant
      "cycle"
      [ app ⫽ { deps = [ b.duild.dep obj ] }
      , obj ⫽ { deps = [ b.duild.dep app ] }
      ]
      [ "app" ]
