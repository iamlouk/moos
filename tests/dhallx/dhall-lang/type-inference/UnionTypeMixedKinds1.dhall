-- RUN: %dhall --check %lang/tests/type-inference/success/unit/UnionTypeMixedKinds1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Sort}}
