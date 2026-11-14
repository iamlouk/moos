-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitEmptyTrailingCommaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{]=[}]}}
