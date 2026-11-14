-- RUN: %dhall --normalize %lang/tests/normalization/success/haskell-tutorial/access/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<Bar : Natural \| Foo : Text>\.Foo}}
