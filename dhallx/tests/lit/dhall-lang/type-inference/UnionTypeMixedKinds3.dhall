-- RUN: %dhall --check %lang/tests/type-inference/success/unit/UnionTypeMixedKinds3A.dhall | FileCheck %s

-- CHECK: {{Kind}}
