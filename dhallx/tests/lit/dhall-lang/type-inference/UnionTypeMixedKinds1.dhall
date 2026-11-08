-- RUN: %dhall --check %lang/tests/type-inference/success/unit/UnionTypeMixedKinds1A.dhall | FileCheck %s

-- CHECK: {{Sort}}
