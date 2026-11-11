-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitEmptyTrailingCommaA.dhall | FileCheck %s

-- CHECK: {{[{]=[}]}}
