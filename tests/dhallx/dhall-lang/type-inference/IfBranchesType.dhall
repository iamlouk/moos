-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IfBranchesTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
