-- RUN: %dhall --normalize %lang/tests/normalization/success/haskell-tutorial/combineTypes/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] foo : [{] bar : Text, baz : Bool [}], qux : Integer [}]}}
