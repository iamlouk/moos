-- RUN: %dhall --parse %lang/tests/parser/success/unit/FieldA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{r\.x}}
