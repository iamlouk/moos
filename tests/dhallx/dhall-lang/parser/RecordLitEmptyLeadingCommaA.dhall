-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitEmptyLeadingCommaA.dhall | FileCheck %s

-- CHECK: {{[{]=[}]}}
