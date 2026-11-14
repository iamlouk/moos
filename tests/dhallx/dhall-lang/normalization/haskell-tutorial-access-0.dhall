-- RUN: %dhall --normalize %lang/tests/normalization/success/haskell-tutorial/access/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"foo"}}
