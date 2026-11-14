-- RUN: %dhall --normalize %lang/tests/normalization/success/haskell-tutorial/prefer/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] bar = "ABC", baz = True, foo = 1 [}]}}
