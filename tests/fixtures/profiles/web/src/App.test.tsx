import { describe, it, expect } from "vitest"
import { render, screen, fireEvent } from "@testing-library/react"
import { App } from "./App"

describe("App unit test", () => {
  it("adds item to list when add button is clicked", () => {
    render(<App />)
    const input = screen.getByLabelText("item-input")
    const button = screen.getByLabelText("add-button")
    fireEvent.change(input, { target: { value: "New Item" } })
    fireEvent.click(button)
    expect(screen.getByText("New Item")).toBeDefined()
  })
})
