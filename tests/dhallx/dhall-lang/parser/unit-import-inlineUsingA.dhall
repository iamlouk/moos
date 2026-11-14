-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/inlineUsingA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://example\.com/foo using \(\[[{] mapKey = "Authorization", mapValue = "token 5199831f4dd3b79e7c5b7e0ebe75d67aa66e79d4" [}]\]\)}}
