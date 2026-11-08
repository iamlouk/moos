-- RUN: %dhall --check %lang/tests/type-inference/success/unit/UnionTypeMixedKinds2A.dhall | FileCheck %s

-- CHECK: {{Sort}}
