-- RUN: %dhall --check %lang/tests/type-inference/success/unit/WithOptionalTypeUnchangedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Optional Natural}}
