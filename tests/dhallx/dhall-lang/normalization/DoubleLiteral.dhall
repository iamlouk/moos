-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/DoubleLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1\.2}}
