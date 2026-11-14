-- RUN: %dhall --check %lang/tests/type-inference/success/unit/UnionTypeTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Kind}}
