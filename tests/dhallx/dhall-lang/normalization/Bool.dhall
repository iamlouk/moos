-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/BoolA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
