-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Kind}}
