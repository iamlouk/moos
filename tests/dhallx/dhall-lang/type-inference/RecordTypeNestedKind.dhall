-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordTypeNestedKindA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Sort}}
