-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IfBranchesKindA.dhall | FileCheck %s

-- CHECK: {{Kind}}
