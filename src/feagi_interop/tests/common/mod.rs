//! A coffee shop category of messages, and a responder answering them, shared by the REST server
//! tests

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::basis::feagi_basis_proc_common::{define_request_category_group, define_request_message_category};
use crate::basis::feagi_message::request::feagi_request_message_category::FeagiCategoryResponder;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;

define_request_message_category! {
    category_name: "CoffeeShop",
    base_path: "shops/$shop_name",
    category_description: "Requests to a coffee shop",
    configurables: {
        shop_name: 16,
    },
    read: {
        "Order": {
            path: "orders/:order_id<u32>",
            description: "Read an order",
            payload: {
                include_price: Option<bool>,
            },
            response: {
                drink: u32,
                price: Option<u32>,
            },
            error: {
                OrderNotFound: "No order has that ID",
            },
        },
        "Status": {
            path: "status",
            description: "Is the shop open",
            response: {
                open: bool,
            },
        },
    },
    create: {
        "Order": {
            path: "orders",
            description: "Order a drink",
            payload: {
                drink: u32,
                size: u8,
            },
            response: {
                order_id: u32,
            },
        },
    },
    edit: {
        "Stock": {
            path: "stock",
            description: "Set how much is in stock, by drink",
            alloc_only: true,
            flatten: true,
            payload: {
                stock: HashMap<String, u32>,
            },
            response: {
                stock: HashMap<String, u32>,
            },
        },
    },
    delete: {
        "Order": {
            path: "orders/:order_id<u32>",
            description: "Cancel an order",
        },
    },
}

pub type Channels = FeagiRequestResponseChannelsAllocBackend;

define_request_category_group! {
    group_name: Shop,
    categories: {
        coffee_shop: CoffeeShopRequestCategory,
    }
}

pub type ShopGroup = ShopRequesters<Channels>;

/// Starts a responder answering every coffee shop request on its own thread, and returns the
/// group and configurables to serve. The shop is named `shop_name`
#[allow(dead_code)] // not every test file starts an uncounted shop
pub fn start_coffee_shop(shop_name: &str) -> (ShopGroup, ShopConfigurables, std::thread::JoinHandle<()>) {
    let (group, configurables, responder_thread, _answered) = start_counting_coffee_shop(shop_name);
    (group, configurables, responder_thread)
}

/// Like `start_coffee_shop`, and also returns how many requests the responder has answered, so a
/// test can tell that a request never reached it
#[allow(dead_code)] // not every test file counts
pub fn start_counting_coffee_shop(shop_name: &str) -> (ShopGroup, ShopConfigurables, std::thread::JoinHandle<()>, &'static AtomicUsize) {
    let (requesters, responders) = ShopRequesters::create_alloc_channel_pairs(4);
    let answered: &'static AtomicUsize = Box::leak(Box::new(AtomicUsize::new(0)));
    let responder_thread = std::thread::spawn(move || answer_coffee_shop_requests(responders.coffee_shop, answered));

    let configurables: &'static CoffeeShopConfigurables = Box::leak(Box::new(CoffeeShopConfigurables {
        shop_name: heapless::String::try_from(shop_name).expect("shop name fits"),
    }));
    (requesters, ShopConfigurables { coffee_shop: configurables }, responder_thread, answered)
}

/// Answers every coffee shop request, until every requester is gone. Order 7 is the only order
fn answer_coffee_shop_requests(responder: FeagiCategoryResponder<CoffeeShopRequestCategory, Channels>, answered: &'static AtomicUsize) {
    block_on_thread(async move {
        loop {
            let result = responder
                .async_process_next(async |request| {
                    answered.fetch_add(1, Ordering::SeqCst);
                    match request {
                        CoffeeShopRequests::ReadOrder(message) if message.order_id == 7 => CoffeeShopResponses::ReadOrder(Ok(ReadOrderFeagiRequestMessageResponse {
                            drink: 2,
                            price: message.include_price.unwrap_or(false).then_some(450),
                        })),
                        CoffeeShopRequests::ReadOrder(_) => CoffeeShopResponses::ReadOrder(Err(ReadOrderFeagiRequestMessageError::OrderNotFound)),
                        CoffeeShopRequests::ReadStatus(_) => CoffeeShopResponses::ReadStatus(Ok(ReadStatusFeagiRequestMessageResponse { open: true })),
                        CoffeeShopRequests::CreateOrder(message) => CoffeeShopResponses::CreateOrder(Ok(CreateOrderFeagiRequestMessageResponse {
                            order_id: 40 + message.drink + u32::from(message.size),
                        })),
                        CoffeeShopRequests::EditStock(message) => CoffeeShopResponses::EditStock(Ok(EditStockFeagiRequestMessageResponse { stock: message.stock })),
                        CoffeeShopRequests::DeleteOrder(_) => CoffeeShopResponses::DeleteOrder(Ok(())),
                        CoffeeShopRequests::Nothing => CoffeeShopResponses::Nothing,
                    }
                })
                .await;
            if result.is_err() {
                break;
            }
        }
    });
}
