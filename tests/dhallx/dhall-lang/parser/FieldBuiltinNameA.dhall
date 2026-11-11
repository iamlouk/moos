-- RUN: %dhall --parse %lang/tests/parser/success/unit/FieldBuiltinNameA.dhall | FileCheck %s

-- CHECK: {{r\.List}}
