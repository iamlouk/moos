-- RUN: %dhall --parse %lang/tests/parser/success/unit/FieldBuiltinNameA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{r\.List}}
