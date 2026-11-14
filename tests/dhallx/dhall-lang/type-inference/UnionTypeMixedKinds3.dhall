-- RUN: %dhall --check %lang/tests/type-inference/success/unit/UnionTypeMixedKinds3A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Kind}}
