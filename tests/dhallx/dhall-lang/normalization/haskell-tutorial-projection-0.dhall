-- RUN: %dhall --normalize %lang/tests/normalization/success/haskell-tutorial/projection/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = 1, y = True [}]}}
