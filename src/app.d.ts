declare global {
  namespace App {
    interface PageState {
      /** How many things that going back should close are open */
      depth?: number;
    }
  }
}

export {};
