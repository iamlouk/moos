-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IfBranchesKindA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Kind}}
