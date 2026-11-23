import React from "react"
import { render, fireEvent } from "@testing-library/react-native"
import { App } from "../../App"

test("pressing increment button updates count text", () => {
  const { getByTestId } = render(<App />)
  const button = getByTestId("increment-button")
  const text = getByTestId("counter-text")
  expect(text.props.children).toEqual(["Count: ", 0])
  fireEvent.press(button)
  expect(text.props.children).toEqual(["Count: ", 1])
})
