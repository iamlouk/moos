-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TrueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{True}}
