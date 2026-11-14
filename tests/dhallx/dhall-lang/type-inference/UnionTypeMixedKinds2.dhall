-- RUN: %dhall --check %lang/tests/type-inference/success/unit/UnionTypeMixedKinds2A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Sort}}
