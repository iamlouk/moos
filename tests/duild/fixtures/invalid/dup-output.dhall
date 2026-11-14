-- Two targets claiming the same output: ninja would only reject it at build
-- time with "multiple rules generate foo.o".
let b = ./base.dhall

in  b.variant
      "dup-output"
      [ b.phony "all", b.recipe "a" [ "foo.o" ], b.recipe "b" [ "foo.o" ] ]
      [ "all" ]
