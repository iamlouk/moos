-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/KindA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Kind}}
